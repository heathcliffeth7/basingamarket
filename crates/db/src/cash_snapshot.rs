use std::{
    collections::BTreeSet,
    fmt::Display,
    path::{Path, PathBuf},
};

use chrono::Utc;
use serde::{Deserialize, Serialize};
use tokio::fs;

use crate::{
    memory::rebuild_cash_ticket_projection_from_snapshot, BusdcMintRow, CashBalanceRow, CashBidRow,
    CashDepositRow, CashResaleRow, CashTradeReservationRow, CashTradeRow, CashWithdrawalQuoteRow,
    CashWithdrawalRow, DbError, InMemoryProjectionStore, PayoutClaimRow, ProfileRow,
    SolDepositQuoteRow, SolDepositRow, TransferDepositQuoteRow, TransferDepositRow,
};

const CASH_PROJECTION_SNAPSHOT_VERSION: u32 = 1;
const CASH_PROJECTION_BACKUP_RETENTION: usize = 20;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CashProjectionSnapshot {
    pub version: u32,
    pub cash_balances: Vec<CashBalanceRow>,
    #[serde(default)]
    pub busdc_mints: Vec<BusdcMintRow>,
    #[serde(default)]
    pub cash_trade_reservations: Vec<CashTradeReservationRow>,
    #[serde(default)]
    pub cash_trades: Vec<CashTradeRow>,
    #[serde(default)]
    pub cash_bids: Vec<CashBidRow>,
    #[serde(default)]
    pub cash_resales: Vec<CashResaleRow>,
    #[serde(default)]
    pub payout_claims: Vec<PayoutClaimRow>,
    #[serde(default)]
    pub profiles: Vec<ProfileRow>,
    pub cash_deposits: Vec<CashDepositRow>,
    pub sol_deposit_quotes: Vec<SolDepositQuoteRow>,
    pub sol_deposits: Vec<SolDepositRow>,
    pub transfer_deposit_quotes: Vec<TransferDepositQuoteRow>,
    pub transfer_deposits: Vec<TransferDepositRow>,
    pub cash_withdrawal_quotes: Vec<CashWithdrawalQuoteRow>,
    pub cash_withdrawals: Vec<CashWithdrawalRow>,
}

impl InMemoryProjectionStore {
    pub async fn cash_projection_snapshot(&self) -> CashProjectionSnapshot {
        let state = self.state.read().await;
        CashProjectionSnapshot {
            version: CASH_PROJECTION_SNAPSHOT_VERSION,
            cash_balances: state.cash_balances.values().cloned().collect(),
            busdc_mints: state.busdc_mints.values().cloned().collect(),
            cash_trade_reservations: state.cash_trade_reservations.values().cloned().collect(),
            cash_trades: state.cash_trades.values().cloned().collect(),
            cash_bids: state.cash_bids.values().cloned().collect(),
            cash_resales: state.cash_resales.values().cloned().collect(),
            payout_claims: state.payout_claims.values().cloned().collect(),
            profiles: state.profiles.values().cloned().collect(),
            cash_deposits: state.cash_deposits.values().cloned().collect(),
            sol_deposit_quotes: state.sol_deposit_quotes.values().cloned().collect(),
            sol_deposits: state.sol_deposits.values().cloned().collect(),
            transfer_deposit_quotes: state.transfer_deposit_quotes.values().cloned().collect(),
            transfer_deposits: state.transfer_deposits.values().cloned().collect(),
            cash_withdrawal_quotes: state.cash_withdrawal_quotes.values().cloned().collect(),
            cash_withdrawals: state.cash_withdrawals.values().cloned().collect(),
        }
    }

    pub async fn replace_cash_projection_snapshot(
        &self,
        snapshot: CashProjectionSnapshot,
    ) -> Result<(), DbError> {
        let mut state = self.state.write().await;
        state.cash_balances = snapshot
            .cash_balances
            .into_iter()
            .map(|row| (row.wallet_address.clone(), row))
            .collect();
        state.busdc_mints = snapshot
            .busdc_mints
            .into_iter()
            .map(|row| (row.mint_id.clone(), row))
            .collect();
        state.cash_trade_reservations = snapshot
            .cash_trade_reservations
            .into_iter()
            .map(|row| (row.trade_id.clone(), row))
            .collect();
        state.cash_trades = snapshot
            .cash_trades
            .into_iter()
            .map(|row| (row.signature.clone(), row))
            .collect();
        state.cash_bids = snapshot
            .cash_bids
            .into_iter()
            .map(|row| (row.bid_id.clone(), row))
            .collect();
        state.cash_resales = snapshot
            .cash_resales
            .into_iter()
            .map(|row| (row.signature.clone(), row))
            .collect();
        state.payout_claims = snapshot
            .payout_claims
            .into_iter()
            .map(|row| (row.ticket_id, row))
            .collect();
        state.profiles = snapshot
            .profiles
            .into_iter()
            .map(|row| (row.wallet_address.clone(), row))
            .collect();
        state.cash_deposits = snapshot
            .cash_deposits
            .into_iter()
            .map(|row| (row.signature.clone(), row))
            .collect();
        state.sol_deposit_quotes = snapshot
            .sol_deposit_quotes
            .into_iter()
            .map(|row| (row.quote_id.clone(), row))
            .collect();
        state.sol_deposits = snapshot
            .sol_deposits
            .into_iter()
            .map(|row| (row.signature.clone(), row))
            .collect();
        state.transfer_deposit_quotes = snapshot
            .transfer_deposit_quotes
            .into_iter()
            .map(|row| (row.quote_id.clone(), row))
            .collect();
        state.transfer_deposits = snapshot
            .transfer_deposits
            .into_iter()
            .map(|row| (row.signature.clone(), row))
            .collect();
        state.cash_withdrawal_quotes = snapshot
            .cash_withdrawal_quotes
            .into_iter()
            .map(|row| (row.quote_id.clone(), row))
            .collect();
        state.cash_withdrawals = snapshot
            .cash_withdrawals
            .into_iter()
            .map(|row| (row.vault_signature.clone(), row))
            .collect();
        rebuild_cash_ticket_projection_from_snapshot(&mut state)?;
        Ok(())
    }

    pub async fn load_cash_projection_snapshot(
        &self,
        path: impl AsRef<Path>,
    ) -> Result<bool, DbError> {
        let bytes = match fs::read(path.as_ref()).await {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(error) => return Err(error.into()),
        };
        let snapshot = serde_json::from_slice::<CashProjectionSnapshot>(&bytes)?;
        self.replace_cash_projection_snapshot(snapshot).await?;
        Ok(true)
    }

    pub async fn save_cash_projection_snapshot(
        &self,
        path: impl AsRef<Path>,
    ) -> Result<(), DbError> {
        let path = path.as_ref();
        let snapshot = self.cash_projection_snapshot().await;
        ensure_full_snapshot_write_is_not_destructive(path, &snapshot).await?;
        write_cash_projection_snapshot(path, &snapshot).await
    }

    pub async fn save_profile_to_cash_projection_snapshot(
        &self,
        path: impl AsRef<Path>,
        profile: ProfileRow,
    ) -> Result<(), DbError> {
        let path = path.as_ref();
        let mut snapshot = match fs::read(path).await {
            Ok(bytes) => serde_json::from_slice::<CashProjectionSnapshot>(&bytes)?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                self.cash_projection_snapshot().await
            }
            Err(error) => return Err(error.into()),
        };
        let original_snapshot = snapshot.clone();

        snapshot.version = CASH_PROJECTION_SNAPSHOT_VERSION;
        snapshot
            .profiles
            .retain(|row| row.wallet_address != profile.wallet_address);
        snapshot.profiles.push(profile);
        snapshot
            .profiles
            .sort_by(|left, right| left.wallet_address.cmp(&right.wallet_address));

        ensure_profile_merge_preserves_ledgers(&original_snapshot, &snapshot)?;
        write_cash_projection_snapshot(path, &snapshot).await?;
        self.merge_missing_cash_projection_rows(snapshot).await
    }

    async fn merge_missing_cash_projection_rows(
        &self,
        snapshot: CashProjectionSnapshot,
    ) -> Result<(), DbError> {
        let mut state = self.state.write().await;
        for row in snapshot.cash_balances {
            state
                .cash_balances
                .entry(row.wallet_address.clone())
                .or_insert(row);
        }
        for row in snapshot.busdc_mints {
            state.busdc_mints.entry(row.mint_id.clone()).or_insert(row);
        }
        for row in snapshot.cash_trade_reservations {
            state
                .cash_trade_reservations
                .entry(row.trade_id.clone())
                .or_insert(row);
        }
        for row in snapshot.cash_trades {
            state
                .cash_trades
                .entry(row.signature.clone())
                .or_insert(row);
        }
        for row in snapshot.cash_bids {
            state.cash_bids.entry(row.bid_id.clone()).or_insert(row);
        }
        for row in snapshot.cash_resales {
            state
                .cash_resales
                .entry(row.signature.clone())
                .or_insert(row);
        }
        for row in snapshot.payout_claims {
            state.payout_claims.entry(row.ticket_id).or_insert(row);
        }
        for row in snapshot.profiles {
            state.profiles.insert(row.wallet_address.clone(), row);
        }
        for row in snapshot.cash_deposits {
            state
                .cash_deposits
                .entry(row.signature.clone())
                .or_insert(row);
        }
        for row in snapshot.sol_deposit_quotes {
            state
                .sol_deposit_quotes
                .entry(row.quote_id.clone())
                .or_insert(row);
        }
        for row in snapshot.sol_deposits {
            state
                .sol_deposits
                .entry(row.signature.clone())
                .or_insert(row);
        }
        for row in snapshot.transfer_deposit_quotes {
            state
                .transfer_deposit_quotes
                .entry(row.quote_id.clone())
                .or_insert(row);
        }
        for row in snapshot.transfer_deposits {
            state
                .transfer_deposits
                .entry(row.signature.clone())
                .or_insert(row);
        }
        for row in snapshot.cash_withdrawal_quotes {
            state
                .cash_withdrawal_quotes
                .entry(row.quote_id.clone())
                .or_insert(row);
        }
        for row in snapshot.cash_withdrawals {
            state
                .cash_withdrawals
                .entry(row.vault_signature.clone())
                .or_insert(row);
        }
        rebuild_cash_ticket_projection_from_snapshot(&mut state)?;
        Ok(())
    }
}

fn ensure_profile_merge_preserves_ledgers(
    before: &CashProjectionSnapshot,
    after: &CashProjectionSnapshot,
) -> Result<(), DbError> {
    macro_rules! preserve_field {
        ($field:ident) => {
            if before.$field != after.$field {
                return Err(DbError::Projection(format!(
                    "profile metadata update attempted to modify {}",
                    stringify!($field)
                )));
            }
        };
    }

    preserve_field!(cash_balances);
    preserve_field!(busdc_mints);
    preserve_field!(cash_trade_reservations);
    preserve_field!(cash_trades);
    preserve_field!(cash_bids);
    preserve_field!(cash_resales);
    preserve_field!(payout_claims);
    preserve_field!(cash_deposits);
    preserve_field!(sol_deposit_quotes);
    preserve_field!(sol_deposits);
    preserve_field!(transfer_deposit_quotes);
    preserve_field!(transfer_deposits);
    preserve_field!(cash_withdrawal_quotes);
    preserve_field!(cash_withdrawals);

    Ok(())
}

async fn ensure_full_snapshot_write_is_not_destructive(
    path: &Path,
    next: &CashProjectionSnapshot,
) -> Result<(), DbError> {
    let bytes = match fs::read(path).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };
    let previous = serde_json::from_slice::<CashProjectionSnapshot>(&bytes)?;
    ensure_full_snapshot_preserves_account_history(&previous, next)
}

fn ensure_full_snapshot_preserves_account_history(
    previous: &CashProjectionSnapshot,
    next: &CashProjectionSnapshot,
) -> Result<(), DbError> {
    if snapshot_has_account_history(previous) && snapshot_is_profiles_only(next) {
        return Err(DbError::Projection(
            "cash projection snapshot write would remove all account history".to_owned(),
        ));
    }

    ensure_no_missing_keys(
        "cash_balances",
        previous
            .cash_balances
            .iter()
            .map(|row| row.wallet_address.as_str()),
        next.cash_balances
            .iter()
            .map(|row| row.wallet_address.as_str()),
    )?;
    ensure_no_missing_keys(
        "busdc_mints",
        previous.busdc_mints.iter().map(|row| row.mint_id.as_str()),
        next.busdc_mints.iter().map(|row| row.mint_id.as_str()),
    )?;
    ensure_no_missing_keys(
        "cash_trade_reservations",
        previous
            .cash_trade_reservations
            .iter()
            .map(|row| row.trade_id.as_str()),
        next.cash_trade_reservations
            .iter()
            .map(|row| row.trade_id.as_str()),
    )?;
    ensure_no_missing_keys(
        "cash_trades",
        previous
            .cash_trades
            .iter()
            .map(|row| row.signature.as_str()),
        next.cash_trades.iter().map(|row| row.signature.as_str()),
    )?;
    ensure_no_missing_keys(
        "cash_resales",
        previous
            .cash_resales
            .iter()
            .map(|row| row.signature.as_str()),
        next.cash_resales.iter().map(|row| row.signature.as_str()),
    )?;
    ensure_no_missing_keys(
        "payout_claims",
        previous.payout_claims.iter().map(|row| row.ticket_id),
        next.payout_claims.iter().map(|row| row.ticket_id),
    )?;
    ensure_no_missing_keys(
        "cash_deposits",
        previous
            .cash_deposits
            .iter()
            .map(|row| row.signature.as_str()),
        next.cash_deposits.iter().map(|row| row.signature.as_str()),
    )?;
    ensure_no_missing_keys(
        "sol_deposit_quotes",
        previous
            .sol_deposit_quotes
            .iter()
            .map(|row| row.quote_id.as_str()),
        next.sol_deposit_quotes
            .iter()
            .map(|row| row.quote_id.as_str()),
    )?;
    ensure_no_missing_keys(
        "sol_deposits",
        previous
            .sol_deposits
            .iter()
            .map(|row| row.signature.as_str()),
        next.sol_deposits.iter().map(|row| row.signature.as_str()),
    )?;
    ensure_no_missing_keys(
        "transfer_deposit_quotes",
        previous
            .transfer_deposit_quotes
            .iter()
            .map(|row| row.quote_id.as_str()),
        next.transfer_deposit_quotes
            .iter()
            .map(|row| row.quote_id.as_str()),
    )?;
    ensure_no_missing_keys(
        "transfer_deposits",
        previous
            .transfer_deposits
            .iter()
            .map(|row| row.signature.as_str()),
        next.transfer_deposits
            .iter()
            .map(|row| row.signature.as_str()),
    )?;
    ensure_no_missing_keys(
        "cash_withdrawal_quotes",
        previous
            .cash_withdrawal_quotes
            .iter()
            .map(|row| row.quote_id.as_str()),
        next.cash_withdrawal_quotes
            .iter()
            .map(|row| row.quote_id.as_str()),
    )?;
    ensure_no_missing_keys(
        "cash_withdrawals",
        previous
            .cash_withdrawals
            .iter()
            .map(|row| row.vault_signature.as_str()),
        next.cash_withdrawals
            .iter()
            .map(|row| row.vault_signature.as_str()),
    )?;

    Ok(())
}

fn ensure_no_missing_keys<T>(
    field: &str,
    previous: impl Iterator<Item = T>,
    next: impl Iterator<Item = T>,
) -> Result<(), DbError>
where
    T: Ord + Display,
{
    let previous = previous.collect::<BTreeSet<_>>();
    let next = next.collect::<BTreeSet<_>>();
    if let Some(missing) = previous.difference(&next).next() {
        return Err(DbError::Projection(format!(
            "cash projection snapshot write would remove {field} entry {missing}",
        )));
    }
    Ok(())
}

fn snapshot_is_profiles_only(snapshot: &CashProjectionSnapshot) -> bool {
    !snapshot.profiles.is_empty() && !snapshot_has_account_history(snapshot)
}

fn snapshot_has_account_history(snapshot: &CashProjectionSnapshot) -> bool {
    !snapshot.cash_balances.is_empty()
        || !snapshot.busdc_mints.is_empty()
        || !snapshot.cash_trade_reservations.is_empty()
        || !snapshot.cash_trades.is_empty()
        || !snapshot.cash_bids.is_empty()
        || !snapshot.cash_resales.is_empty()
        || !snapshot.payout_claims.is_empty()
        || !snapshot.cash_deposits.is_empty()
        || !snapshot.sol_deposit_quotes.is_empty()
        || !snapshot.sol_deposits.is_empty()
        || !snapshot.transfer_deposit_quotes.is_empty()
        || !snapshot.transfer_deposits.is_empty()
        || !snapshot.cash_withdrawal_quotes.is_empty()
        || !snapshot.cash_withdrawals.is_empty()
}

async fn write_cash_projection_snapshot(
    path: &Path,
    snapshot: &CashProjectionSnapshot,
) -> Result<(), DbError> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent).await?;
    }

    let bytes = serde_json::to_vec_pretty(&snapshot)?;
    backup_existing_cash_projection_snapshot(path).await?;
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or_else(|| DbError::Projection("cash snapshot path has no file name".to_owned()))?;
    let tmp_path = path.with_file_name(format!(".{file_name}.tmp"));
    fs::write(&tmp_path, bytes).await?;
    fs::rename(&tmp_path, path).await?;
    Ok(())
}

async fn backup_existing_cash_projection_snapshot(path: &Path) -> Result<(), DbError> {
    match fs::metadata(path).await {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    }

    let backup_path = cash_projection_backup_path(path)?;
    if let Some(parent) = backup_path.parent() {
        fs::create_dir_all(parent).await?;
    }
    fs::copy(path, &backup_path).await?;
    prune_cash_projection_backups(path).await
}

fn cash_projection_backup_path(path: &Path) -> Result<PathBuf, DbError> {
    let (prefix, suffix) = cash_projection_backup_name_parts(path)?;
    let timestamp = Utc::now().format("%Y%m%dT%H%M%S%9fZ");
    let file_name = match suffix {
        Some(suffix) => format!("{prefix}{timestamp}.{suffix}"),
        None => format!("{prefix}{timestamp}"),
    };
    Ok(cash_projection_backup_dir(path).join(file_name))
}

fn cash_projection_backup_name_parts(path: &Path) -> Result<(String, Option<String>), DbError> {
    let stem = path
        .file_stem()
        .and_then(|value| value.to_str())
        .ok_or_else(|| DbError::Projection("cash snapshot path has no file stem".to_owned()))?;
    let suffix = path
        .extension()
        .and_then(|value| value.to_str())
        .map(str::to_owned);
    Ok((format!("{stem}."), suffix))
}

fn cash_projection_backup_dir(path: &Path) -> PathBuf {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("backups")
}

async fn prune_cash_projection_backups(path: &Path) -> Result<(), DbError> {
    let backup_dir = cash_projection_backup_dir(path);
    let (prefix, suffix) = cash_projection_backup_name_parts(path)?;
    let suffix = suffix.map(|suffix| format!(".{suffix}"));
    let mut entries = Vec::new();
    let mut read_dir = match fs::read_dir(&backup_dir).await {
        Ok(read_dir) => read_dir,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };

    while let Some(entry) = read_dir.next_entry().await? {
        if !entry.file_type().await?.is_file() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        let suffix_matches = suffix
            .as_deref()
            .map(|suffix| name.ends_with(suffix))
            .unwrap_or(true);
        if name.starts_with(&prefix) && suffix_matches {
            entries.push((name, entry.path()));
        }
    }

    if entries.len() <= CASH_PROJECTION_BACKUP_RETENTION {
        return Ok(());
    }

    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let remove_count = entries.len() - CASH_PROJECTION_BACKUP_RETENTION;
    for (_, path) in entries.into_iter().take(remove_count) {
        fs::remove_file(path).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::EventMeta;
    use basingamarket_domain::TicketStatus;
    use chrono::{DateTime, Utc};
    use uuid::Uuid;

    const TEST_OWNER: &str = "4zMMC9srt5Ri5X14GAgXhaHii3GnPAEERYPJgZJDncDU";
    const TEST_TREASURY: &str = "So11111111111111111111111111111111111111112";

    fn snapshot_with_balance(amount: u128, now: DateTime<Utc>) -> CashProjectionSnapshot {
        CashProjectionSnapshot {
            version: CASH_PROJECTION_SNAPSHOT_VERSION,
            cash_balances: vec![CashBalanceRow {
                wallet_address: TEST_OWNER.to_owned(),
                cash_balance: amount,
                updated_at: now,
            }],
            busdc_mints: vec![],
            cash_trade_reservations: vec![],
            cash_trades: vec![],
            cash_bids: vec![],
            cash_resales: vec![],
            payout_claims: vec![],
            profiles: vec![],
            cash_deposits: vec![],
            sol_deposit_quotes: vec![],
            sol_deposits: vec![],
            transfer_deposit_quotes: vec![],
            transfer_deposits: vec![],
            cash_withdrawal_quotes: vec![],
            cash_withdrawals: vec![],
        }
    }

    fn snapshot_with_account_history(now: DateTime<Utc>) -> CashProjectionSnapshot {
        let mut snapshot = snapshot_with_balance(8_490_000, now);
        snapshot.cash_trades.push(CashTradeRow {
            trade_id: "trade-1".to_owned(),
            wallet_address: TEST_OWNER.to_owned(),
            signature: "cash-buy-signature".to_owned(),
            mint: TEST_OWNER.to_owned(),
            vault_token_account: TEST_TREASURY.to_owned(),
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
        });
        snapshot.payout_claims.push(PayoutClaimRow {
            ticket_id: 42,
            claimer: TEST_OWNER.to_owned(),
            amount: 1_100_000,
            slot: 99,
            signature: "claim-signature".to_owned(),
            created_at: now,
        });
        snapshot.cash_deposits.push(CashDepositRow {
            wallet_address: TEST_OWNER.to_owned(),
            signature: "cash-deposit-signature".to_owned(),
            mint: TEST_OWNER.to_owned(),
            vault_token_account: TEST_TREASURY.to_owned(),
            amount: 2_000_000,
            slot: 42,
            created_at: now,
        });
        snapshot.cash_withdrawals.push(CashWithdrawalRow {
            wallet_address: TEST_OWNER.to_owned(),
            destination_wallet: Some(TEST_OWNER.to_owned()),
            quote_id: "withdraw-quote-1".to_owned(),
            user_signature: "withdraw-user-signature".to_owned(),
            vault_signature: "withdraw-vault-signature".to_owned(),
            mint: TEST_OWNER.to_owned(),
            vault_token_account: TEST_TREASURY.to_owned(),
            destination_token_account: TEST_OWNER.to_owned(),
            amount: 1_000_000,
            created_at: now,
        });
        snapshot
    }

    #[tokio::test]
    async fn cash_projection_snapshot_round_trips_cash_ledgers() {
        let path = std::env::temp_dir().join(format!(
            "basingamarket-cash-projection-{}.json",
            Uuid::new_v4()
        ));
        let store = InMemoryProjectionStore::default();
        store
            .insert_sol_deposit_quote(SolDepositQuoteRow {
                quote_id: "quote-1".to_owned(),
                wallet_address: TEST_OWNER.to_owned(),
                cash_amount: 5_000_000,
                lamports: 33_333_333,
                price: 150_000_000,
                treasury: TEST_TREASURY.to_owned(),
                expires_at: Utc::now() + chrono::Duration::seconds(60),
                used_signature: None,
                created_at: Utc::now(),
            })
            .await;
        store
            .record_sol_deposit(SolDepositRow {
                wallet_address: TEST_OWNER.to_owned(),
                signature: "sol-deposit-signature".to_owned(),
                quote_id: "quote-1".to_owned(),
                treasury: TEST_TREASURY.to_owned(),
                lamports: 33_333_333,
                cash_amount: 5_000_000,
                price: 150_000_000,
                slot: 42,
                created_at: Utc::now(),
            })
            .await
            .unwrap();
        store
            .upsert_profile(ProfileRow {
                wallet_address: TEST_OWNER.to_owned(),
                username: Some("signal_runner".to_owned()),
                x_subject: Some("twitter-subject".to_owned()),
                x_username: Some("signal_runner".to_owned()),
                x_display_name: Some("Signal Runner".to_owned()),
                x_avatar_url: None,
                x_verified_at: Some(Utc::now()),
                display_name: None,
                avatar_url: None,
                updated_at: Utc::now(),
            })
            .await;

        store.save_cash_projection_snapshot(&path).await.unwrap();
        let reloaded = InMemoryProjectionStore::default();
        assert!(reloaded.load_cash_projection_snapshot(&path).await.unwrap());

        assert_eq!(
            reloaded
                .get_cash_balance(TEST_OWNER)
                .await
                .unwrap()
                .cash_balance,
            5_000_000
        );
        assert_eq!(
            reloaded
                .get_profile(TEST_OWNER)
                .await
                .and_then(|profile| profile.username),
            Some("signal_runner".to_owned())
        );
        assert_eq!(
            reloaded
                .get_profile(TEST_OWNER)
                .await
                .and_then(|profile| profile.x_username),
            Some("signal_runner".to_owned())
        );
        assert!(reloaded
            .get_sol_deposit("sol-deposit-signature")
            .await
            .is_some());
        assert_eq!(reloaded.total_cash_balance().await.unwrap(), 5_000_000);

        let _ = fs::remove_file(path).await;
    }

    #[tokio::test]
    async fn profile_snapshot_merge_preserves_cash_ledgers() {
        let root = std::env::temp_dir().join(format!(
            "basingamarket-profile-merge-projection-{}",
            Uuid::new_v4()
        ));
        let path = root.join("projection-store.json");
        fs::create_dir_all(&root).await.unwrap();
        let now = Utc::now();
        let snapshot = CashProjectionSnapshot {
            version: CASH_PROJECTION_SNAPSHOT_VERSION,
            cash_balances: vec![CashBalanceRow {
                wallet_address: TEST_OWNER.to_owned(),
                cash_balance: 8_490_000,
                updated_at: now,
            }],
            busdc_mints: vec![BusdcMintRow {
                mint_id: "mint-1".to_owned(),
                wallet_address: TEST_OWNER.to_owned(),
                mint_day: "2026-05-20".to_owned(),
                amount: 50_000_000_000,
                created_at: now,
            }],
            cash_trade_reservations: vec![],
            cash_trades: vec![CashTradeRow {
                trade_id: "trade-1".to_owned(),
                wallet_address: TEST_OWNER.to_owned(),
                signature: "cash-buy-signature".to_owned(),
                mint: TEST_OWNER.to_owned(),
                vault_token_account: TEST_TREASURY.to_owned(),
                market_id: 1,
                round_id: 5928349,
                position_lot: "lot".to_owned(),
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
            profiles: vec![ProfileRow {
                wallet_address: TEST_OWNER.to_owned(),
                username: Some("old_name".to_owned()),
                x_subject: None,
                x_username: None,
                x_display_name: None,
                x_avatar_url: None,
                x_verified_at: None,
                display_name: None,
                avatar_url: None,
                updated_at: now,
            }],
            cash_deposits: vec![CashDepositRow {
                wallet_address: TEST_OWNER.to_owned(),
                signature: "cash-deposit-signature".to_owned(),
                mint: TEST_OWNER.to_owned(),
                vault_token_account: TEST_TREASURY.to_owned(),
                amount: 2_000_000,
                slot: 42,
                created_at: now,
            }],
            sol_deposit_quotes: vec![],
            sol_deposits: vec![SolDepositRow {
                wallet_address: TEST_OWNER.to_owned(),
                signature: "sol-deposit-signature".to_owned(),
                quote_id: "quote-1".to_owned(),
                treasury: TEST_TREASURY.to_owned(),
                lamports: 33_333_333,
                cash_amount: 5_000_000,
                price: 150_000_000,
                slot: 43,
                created_at: now,
            }],
            transfer_deposit_quotes: vec![],
            transfer_deposits: vec![],
            cash_withdrawal_quotes: vec![],
            cash_withdrawals: vec![CashWithdrawalRow {
                wallet_address: TEST_OWNER.to_owned(),
                destination_wallet: Some(TEST_OWNER.to_owned()),
                quote_id: "withdraw-quote-1".to_owned(),
                user_signature: "withdraw-user-signature".to_owned(),
                vault_signature: "withdraw-vault-signature".to_owned(),
                mint: TEST_OWNER.to_owned(),
                vault_token_account: TEST_TREASURY.to_owned(),
                destination_token_account: TEST_OWNER.to_owned(),
                amount: 1_000_000,
                created_at: now,
            }],
        };
        let original_cash_balances = snapshot.cash_balances.clone();
        let original_busdc_mints = snapshot.busdc_mints.clone();
        let original_cash_deposits = snapshot.cash_deposits.clone();
        let original_sol_deposits = snapshot.sol_deposits.clone();
        let original_cash_trades = snapshot.cash_trades.clone();
        let original_cash_withdrawals = snapshot.cash_withdrawals.clone();
        fs::write(&path, serde_json::to_vec_pretty(&snapshot).unwrap())
            .await
            .unwrap();

        let store = InMemoryProjectionStore::default();
        store
            .save_profile_to_cash_projection_snapshot(
                &path,
                ProfileRow {
                    wallet_address: TEST_OWNER.to_owned(),
                    username: Some("signal_runner".to_owned()),
                    x_subject: Some("twitter-subject".to_owned()),
                    x_username: Some("signal_runner".to_owned()),
                    x_display_name: Some("Signal Runner".to_owned()),
                    x_avatar_url: None,
                    x_verified_at: Some(now),
                    display_name: None,
                    avatar_url: None,
                    updated_at: now,
                },
            )
            .await
            .unwrap();

        let bytes = fs::read(&path).await.unwrap();
        let reloaded = serde_json::from_slice::<CashProjectionSnapshot>(&bytes).unwrap();
        assert_eq!(reloaded.cash_balances, original_cash_balances);
        assert_eq!(reloaded.busdc_mints, original_busdc_mints);
        assert_eq!(reloaded.cash_deposits, original_cash_deposits);
        assert_eq!(reloaded.sol_deposits, original_sol_deposits);
        assert_eq!(reloaded.cash_trades, original_cash_trades);
        assert_eq!(reloaded.cash_withdrawals, original_cash_withdrawals);
        assert_eq!(reloaded.profiles.len(), 1);
        assert_eq!(
            reloaded.profiles[0].username.as_deref(),
            Some("signal_runner")
        );
        assert_eq!(
            reloaded.profiles[0].x_username.as_deref(),
            Some("signal_runner")
        );

        let _ = fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn cash_snapshot_write_backs_up_existing_file_and_prunes_old_backups() {
        let root =
            std::env::temp_dir().join(format!("basingamarket-cash-backup-{}", Uuid::new_v4()));
        let path = root.join("projection-store.json");
        let backup_dir = root.join("backups");
        fs::create_dir_all(&backup_dir).await.unwrap();
        let now = Utc::now();
        fs::write(
            &path,
            serde_json::to_vec_pretty(&snapshot_with_balance(123, now)).unwrap(),
        )
        .await
        .unwrap();
        for index in 0..21 {
            fs::write(
                backup_dir.join(format!(
                    "projection-store.20000101T0000{index:02}000000000Z.json"
                )),
                serde_json::to_vec_pretty(&snapshot_with_balance(999, now)).unwrap(),
            )
            .await
            .unwrap();
        }

        let store = InMemoryProjectionStore::default();
        store
            .upsert_cash_balance(CashBalanceRow {
                wallet_address: TEST_OWNER.to_owned(),
                cash_balance: 456,
                updated_at: now,
            })
            .await;
        store.save_cash_projection_snapshot(&path).await.unwrap();

        let current =
            serde_json::from_slice::<CashProjectionSnapshot>(&fs::read(&path).await.unwrap())
                .unwrap();
        assert_eq!(current.cash_balances[0].cash_balance, 456);

        let mut backup_names = Vec::new();
        let mut found_previous_snapshot = false;
        let mut read_dir = fs::read_dir(&backup_dir).await.unwrap();
        while let Some(entry) = read_dir.next_entry().await.unwrap() {
            let name = entry.file_name().to_str().unwrap().to_owned();
            if let Ok(snapshot) = serde_json::from_slice::<CashProjectionSnapshot>(
                &fs::read(entry.path()).await.unwrap(),
            ) {
                found_previous_snapshot |= snapshot
                    .cash_balances
                    .first()
                    .is_some_and(|row| row.cash_balance == 123);
            }
            backup_names.push(name);
        }
        backup_names.sort();
        assert_eq!(backup_names.len(), CASH_PROJECTION_BACKUP_RETENTION);
        assert!(!backup_names
            .iter()
            .any(|name| name == "projection-store.20000101T000000000000000Z.json"));
        assert!(found_previous_snapshot);

        let _ = fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn full_snapshot_write_rejects_empty_memory_over_existing_account_history() {
        let root =
            std::env::temp_dir().join(format!("basingamarket-wipe-guard-{}", Uuid::new_v4()));
        let path = root.join("projection-store.json");
        fs::create_dir_all(&root).await.unwrap();
        let previous = snapshot_with_account_history(Utc::now());
        fs::write(&path, serde_json::to_vec_pretty(&previous).unwrap())
            .await
            .unwrap();

        let store = InMemoryProjectionStore::default();
        let error = store
            .save_cash_projection_snapshot(&path)
            .await
            .unwrap_err();

        assert!(error.to_string().contains("cash_balances"));
        let reloaded =
            serde_json::from_slice::<CashProjectionSnapshot>(&fs::read(&path).await.unwrap())
                .unwrap();
        assert_eq!(reloaded.cash_balances, previous.cash_balances);
        assert_eq!(reloaded.cash_trades, previous.cash_trades);
        assert_eq!(reloaded.payout_claims, previous.payout_claims);
        assert_eq!(reloaded.cash_deposits, previous.cash_deposits);
        assert_eq!(reloaded.cash_withdrawals, previous.cash_withdrawals);

        let _ = fs::remove_dir_all(root).await;
    }

    #[tokio::test]
    async fn full_snapshot_write_allows_balance_changes_and_new_history_rows() {
        let root =
            std::env::temp_dir().join(format!("basingamarket-wipe-positive-{}", Uuid::new_v4()));
        let path = root.join("projection-store.json");
        fs::create_dir_all(&root).await.unwrap();
        let now = Utc::now();
        fs::write(
            &path,
            serde_json::to_vec_pretty(&snapshot_with_balance(8_490_000, now)).unwrap(),
        )
        .await
        .unwrap();
        let mut next = snapshot_with_balance(7_000_000, now);
        next.cash_deposits.push(CashDepositRow {
            wallet_address: TEST_OWNER.to_owned(),
            signature: "new-cash-deposit-signature".to_owned(),
            mint: TEST_OWNER.to_owned(),
            vault_token_account: TEST_TREASURY.to_owned(),
            amount: 1_000_000,
            slot: 43,
            created_at: now,
        });
        next.cash_withdrawals.push(CashWithdrawalRow {
            wallet_address: TEST_OWNER.to_owned(),
            destination_wallet: Some(TEST_OWNER.to_owned()),
            quote_id: "new-withdraw-quote".to_owned(),
            user_signature: "new-withdraw-user-signature".to_owned(),
            vault_signature: "new-withdraw-vault-signature".to_owned(),
            mint: TEST_OWNER.to_owned(),
            vault_token_account: TEST_TREASURY.to_owned(),
            destination_token_account: TEST_OWNER.to_owned(),
            amount: 1_490_000,
            created_at: now,
        });

        let store = InMemoryProjectionStore::default();
        store.replace_cash_projection_snapshot(next).await.unwrap();
        store.save_cash_projection_snapshot(&path).await.unwrap();

        let reloaded =
            serde_json::from_slice::<CashProjectionSnapshot>(&fs::read(&path).await.unwrap())
                .unwrap();
        assert_eq!(reloaded.cash_balances[0].cash_balance, 7_000_000);
        assert_eq!(reloaded.cash_deposits.len(), 1);
        assert_eq!(reloaded.cash_withdrawals.len(), 1);

        let _ = fs::remove_dir_all(root).await;
    }

    #[test]
    fn full_snapshot_guard_rejects_missing_history_keys() {
        let previous = snapshot_with_account_history(Utc::now());

        let mut next = previous.clone();
        next.profiles.push(ProfileRow {
            wallet_address: TEST_OWNER.to_owned(),
            username: Some("signal_runner".to_owned()),
            x_subject: None,
            x_username: None,
            x_display_name: None,
            x_avatar_url: None,
            x_verified_at: None,
            display_name: None,
            avatar_url: None,
            updated_at: Utc::now(),
        });
        next.cash_balances.clear();
        next.cash_trades.clear();
        next.payout_claims.clear();
        next.cash_deposits.clear();
        next.cash_withdrawals.clear();
        let error = ensure_full_snapshot_preserves_account_history(&previous, &next).unwrap_err();
        assert!(error.to_string().contains("all account history"));

        let mut next = previous.clone();
        next.cash_trades.clear();
        let error = ensure_full_snapshot_preserves_account_history(&previous, &next).unwrap_err();
        assert!(error.to_string().contains("cash_trades"));

        let mut next = previous.clone();
        next.payout_claims.clear();
        let error = ensure_full_snapshot_preserves_account_history(&previous, &next).unwrap_err();
        assert!(error.to_string().contains("payout_claims"));

        let mut next = previous.clone();
        next.cash_deposits.clear();
        let error = ensure_full_snapshot_preserves_account_history(&previous, &next).unwrap_err();
        assert!(error.to_string().contains("cash_deposits"));

        let mut next = previous.clone();
        next.cash_withdrawals.clear();
        let error = ensure_full_snapshot_preserves_account_history(&previous, &next).unwrap_err();
        assert!(error.to_string().contains("cash_withdrawals"));
    }

    #[test]
    fn full_snapshot_guard_allows_cash_bid_removal_without_history_loss() {
        let mut previous = snapshot_with_balance(8_490_000, Utc::now());
        previous.cash_bids.push(CashBidRow {
            bid_id: "bid-1".to_owned(),
            market_id: 1,
            round_id: 5928462,
            side: "UP".to_owned(),
            buyer_wallet: TEST_OWNER.to_owned(),
            price_per_ticket: 100_000,
            max_usdc: 1_000_000,
            remaining_usdc: 1_000_000,
            status: "active".to_owned(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        });
        let mut next = previous.clone();
        next.cash_bids.clear();

        ensure_full_snapshot_preserves_account_history(&previous, &next).unwrap();
    }

    #[test]
    fn profile_merge_rejects_cash_ledger_changes() {
        let now = Utc::now();
        let mut before = snapshot_with_balance(8_490_000, now);
        before.cash_trades.push(CashTradeRow {
            trade_id: "trade-1".to_owned(),
            wallet_address: TEST_OWNER.to_owned(),
            signature: "cash-buy-signature".to_owned(),
            mint: TEST_OWNER.to_owned(),
            vault_token_account: TEST_TREASURY.to_owned(),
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
        });
        before.payout_claims.push(PayoutClaimRow {
            ticket_id: 42,
            claimer: TEST_OWNER.to_owned(),
            amount: 1_100_000,
            slot: 99,
            signature: "claim-signature".to_owned(),
            created_at: now,
        });

        let mut after = before.clone();
        after.cash_balances.clear();

        let error = ensure_profile_merge_preserves_ledgers(&before, &after).unwrap_err();
        assert!(error.to_string().contains("cash_balances"));

        let mut after = before.clone();
        after.cash_trades.clear();

        let error = ensure_profile_merge_preserves_ledgers(&before, &after).unwrap_err();
        assert!(error.to_string().contains("cash_trades"));

        let mut after = before.clone();
        after.payout_claims.clear();

        let error = ensure_profile_merge_preserves_ledgers(&before, &after).unwrap_err();
        assert!(error.to_string().contains("payout_claims"));
    }

    #[tokio::test]
    async fn cash_trade_snapshot_round_trips_market_id() {
        let path = std::env::temp_dir().join(format!(
            "basingamarket-cash-trade-projection-{}.json",
            Uuid::new_v4()
        ));
        let store = InMemoryProjectionStore::default();
        let now = Utc::now();
        store
            .upsert_cash_balance(CashBalanceRow {
                wallet_address: TEST_OWNER.to_owned(),
                cash_balance: 5_000_000,
                updated_at: now,
            })
            .await;
        store
            .reserve_cash_trade(CashTradeReservationRow {
                trade_id: "trade-1".to_owned(),
                wallet_address: TEST_OWNER.to_owned(),
                amount: 1_000_000,
                released: false,
                completed_signature: None,
                created_at: now,
                updated_at: now,
            })
            .await
            .unwrap();
        store
            .record_cash_trade(CashTradeRow {
                trade_id: "trade-1".to_owned(),
                wallet_address: TEST_OWNER.to_owned(),
                signature: "cash-buy-signature".to_owned(),
                mint: TEST_OWNER.to_owned(),
                vault_token_account: TEST_TREASURY.to_owned(),
                market_id: 1,
                round_id: 5928349,
                position_lot: "lot".to_owned(),
                lot_id: 42,
                side: "UP".to_owned(),
                usdc_in: 1_000_000,
                fee_usdc: 5_000,
                net_usdc: 995_000,
                tickets_out: 1_900_000,
                created_at: now,
            })
            .await
            .unwrap();

        store.save_cash_projection_snapshot(&path).await.unwrap();
        let reloaded = InMemoryProjectionStore::default();
        assert!(reloaded.load_cash_projection_snapshot(&path).await.unwrap());
        let snapshot = reloaded.cash_projection_snapshot().await;

        assert_eq!(snapshot.cash_trades[0].market_id, 1);
        assert_eq!(
            reloaded.cash_trade_side_volume(1, 5928349, "UP").await,
            995_000
        );
        assert_eq!(reloaded.cash_trade_side_volume(2, 5928349, "UP").await, 0);
        let ticket = reloaded.get_ticket(42).await.unwrap();
        assert_eq!(ticket.market_id, 1);
        assert_eq!(ticket.round_id, 5928349);
        assert_eq!(ticket.current_owner, TEST_OWNER);
        assert_eq!(ticket.reward_shares, 1_900_000);

        let _ = fs::remove_file(path).await;
    }

    #[tokio::test]
    async fn cash_snapshot_preserves_claim_idempotency() {
        let path = std::env::temp_dir().join(format!(
            "basingamarket-cash-claim-projection-{}.json",
            Uuid::new_v4()
        ));
        let store = InMemoryProjectionStore::default();
        let now = Utc::now();
        store
            .upsert_cash_balance(CashBalanceRow {
                wallet_address: TEST_OWNER.to_owned(),
                cash_balance: 1_000_000,
                updated_at: now,
            })
            .await;
        store
            .reserve_cash_trade(CashTradeReservationRow {
                trade_id: "trade-claim".to_owned(),
                wallet_address: TEST_OWNER.to_owned(),
                amount: 1_000_000,
                released: false,
                completed_signature: None,
                created_at: now,
                updated_at: now,
            })
            .await
            .unwrap();
        store
            .record_cash_trade(CashTradeRow {
                trade_id: "trade-claim".to_owned(),
                wallet_address: TEST_OWNER.to_owned(),
                signature: "cash-buy-claim".to_owned(),
                mint: TEST_OWNER.to_owned(),
                vault_token_account: TEST_TREASURY.to_owned(),
                market_id: 1,
                round_id: 5928474,
                position_lot: "lot-claim".to_owned(),
                lot_id: 77,
                side: "UP".to_owned(),
                usdc_in: 1_000_000,
                fee_usdc: 5_000,
                net_usdc: 995_000,
                tickets_out: 1_900_000,
                created_at: now,
            })
            .await
            .unwrap();
        store
            .claim_ticket_to_cash(
                77,
                TEST_OWNER.to_owned(),
                995_000,
                &EventMeta::fixture(8, 0),
            )
            .await
            .unwrap();

        store.save_cash_projection_snapshot(&path).await.unwrap();
        let reloaded = InMemoryProjectionStore::default();
        assert!(reloaded.load_cash_projection_snapshot(&path).await.unwrap());
        let ticket = reloaded.get_ticket(77).await.unwrap();
        assert!(ticket.claimed);
        assert_eq!(ticket.status, TicketStatus::Claimed);
        assert_eq!(ticket.settlement_value_usdc, Some(995_000));
        let duplicate = reloaded
            .claim_ticket_to_cash(
                77,
                TEST_OWNER.to_owned(),
                995_000,
                &EventMeta::fixture(9, 0),
            )
            .await
            .unwrap();
        assert!(!duplicate.credited);

        let _ = fs::remove_file(path).await;
    }

    #[test]
    fn old_withdrawal_snapshot_rows_can_omit_destination_wallet() {
        let quote: CashWithdrawalQuoteRow = serde_json::from_str(
            r#"{
                "quote_id": "withdraw-quote-1",
                "wallet_address": "wallet",
                "destination_token_account": "ata",
                "cash_amount": 1000000,
                "message": "message",
                "expires_at": "2026-05-10T00:00:00Z",
                "used_user_signature": null,
                "created_at": "2026-05-10T00:00:00Z"
            }"#,
        )
        .unwrap();
        let withdrawal: CashWithdrawalRow = serde_json::from_str(
            r#"{
                "wallet_address": "wallet",
                "quote_id": "withdraw-quote-1",
                "user_signature": "user-signature",
                "vault_signature": "vault-signature",
                "mint": "mint",
                "vault_token_account": "vault",
                "destination_token_account": "ata",
                "amount": 1000000,
                "created_at": "2026-05-10T00:00:00Z"
            }"#,
        )
        .unwrap();

        assert_eq!(quote.destination_wallet, None);
        assert_eq!(withdrawal.destination_wallet, None);
    }

    #[test]
    fn legacy_cash_trade_snapshot_rows_can_omit_market_id() {
        let snapshot: CashProjectionSnapshot = serde_json::from_str(
            r#"{
                "version": 1,
                "cash_balances": [],
                "cash_trade_reservations": [],
                "cash_trades": [{
                    "trade_id": "trade-1",
                    "wallet_address": "wallet",
                    "signature": "cash-buy-signature",
                    "mint": "mint",
                    "vault_token_account": "vault",
                    "round_id": 5928349,
                    "position_lot": "lot",
                    "lot_id": 42,
                    "side": "UP",
                    "usdc_in": 1000000,
                    "fee_usdc": 5000,
                    "net_usdc": 995000,
                    "tickets_out": 1900000,
                    "created_at": "2026-05-10T00:00:00Z"
                }],
                "cash_deposits": [],
                "sol_deposit_quotes": [],
                "sol_deposits": [],
                "transfer_deposit_quotes": [],
                "transfer_deposits": [],
                "cash_withdrawal_quotes": [],
                "cash_withdrawals": []
            }"#,
        )
        .unwrap();

        assert_eq!(snapshot.cash_trades[0].market_id, 0);
    }

    #[tokio::test]
    async fn legacy_cash_trade_market_id_can_be_backfilled() {
        let mut snapshot: CashProjectionSnapshot = serde_json::from_str(
            r#"{
                "version": 1,
                "cash_balances": [],
                "cash_trade_reservations": [],
                "cash_trades": [{
                    "trade_id": "trade-1",
                    "wallet_address": "wallet",
                    "signature": "cash-buy-signature",
                    "mint": "mint",
                    "vault_token_account": "vault",
                    "round_id": 5928349,
                    "position_lot": "known-lot-pda",
                    "lot_id": 42,
                    "side": "UP",
                    "usdc_in": 1000000,
                    "fee_usdc": 5000,
                    "net_usdc": 995000,
                    "tickets_out": 1900000,
                    "created_at": "2026-05-10T00:00:00Z"
                }],
                "cash_deposits": [],
                "sol_deposit_quotes": [],
                "sol_deposits": [],
                "transfer_deposit_quotes": [],
                "transfer_deposits": [],
                "cash_withdrawal_quotes": [],
                "cash_withdrawals": []
            }"#,
        )
        .unwrap();
        snapshot.cash_trades[0].market_id = 0;
        let store = InMemoryProjectionStore::default();
        store
            .replace_cash_projection_snapshot(snapshot)
            .await
            .unwrap();

        assert_eq!(store.cash_trade_side_volume(1, 5928349, "UP").await, 0);
        let count = store
            .backfill_cash_trade_market_ids(|row| {
                (row.position_lot == "known-lot-pda").then_some(1)
            })
            .await;

        assert_eq!(count, 1);
        assert_eq!(
            store.cash_trade_side_volume(1, 5928349, "UP").await,
            995_000
        );
    }
}
