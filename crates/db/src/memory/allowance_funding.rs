use chrono::Utc;

use crate::{AllowanceFundingRow, CashBalanceRow, DbError, InMemoryProjectionStore};

impl InMemoryProjectionStore {
    pub async fn get_allowance_funding_by_idempotency_key(
        &self,
        idempotency_key: &str,
    ) -> Option<AllowanceFundingRow> {
        self.state
            .read()
            .await
            .allowance_fundings
            .get(idempotency_key)
            .cloned()
    }

    pub async fn get_allowance_funding_by_signature(
        &self,
        funding_signature: &str,
    ) -> Option<AllowanceFundingRow> {
        self.state
            .read()
            .await
            .allowance_fundings
            .values()
            .find(|row| row.funding_signature == funding_signature)
            .cloned()
    }

    pub async fn record_allowance_funding(
        &self,
        row: AllowanceFundingRow,
    ) -> Result<(CashBalanceRow, bool), DbError> {
        let mut state = self.state.write().await;
        if let Some(existing) = state.allowance_fundings.get(&row.idempotency_key) {
            let balance = state
                .cash_balances
                .get(&existing.wallet_address)
                .cloned()
                .unwrap_or(CashBalanceRow {
                    wallet_address: existing.wallet_address.clone(),
                    cash_balance: 0,
                    updated_at: existing.updated_at,
                });
            return Ok((balance, false));
        }
        if state
            .allowance_fundings
            .values()
            .any(|existing| existing.funding_signature == row.funding_signature)
        {
            return Err(DbError::Projection(
                "allowance funding signature already exists".to_owned(),
            ));
        }

        let current = state
            .cash_balances
            .get(&row.wallet_address)
            .map(|balance| balance.cash_balance)
            .unwrap_or(0);
        let next = current
            .checked_add(row.amount)
            .ok_or_else(|| DbError::Projection("cash balance overflow".to_owned()))?;
        let balance = CashBalanceRow {
            wallet_address: row.wallet_address.clone(),
            cash_balance: next,
            updated_at: row.updated_at,
        };
        state
            .allowance_fundings
            .insert(row.idempotency_key.clone(), row);
        state
            .cash_balances
            .insert(balance.wallet_address.clone(), balance.clone());
        Ok((balance, true))
    }

    pub async fn mark_allowance_funding_trade(
        &self,
        idempotency_key: &str,
        trade_signature: String,
    ) -> Result<Option<AllowanceFundingRow>, DbError> {
        let mut state = self.state.write().await;
        let Some(row) = state.allowance_fundings.get_mut(idempotency_key) else {
            return Ok(None);
        };
        row.trade_signature = Some(trade_signature);
        row.status = "confirmed".to_owned();
        row.updated_at = Utc::now();
        Ok(Some(row.clone()))
    }
}
