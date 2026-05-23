use basingamarket_db::TicketRow;

use crate::{crypto_projection, AppState};

pub(crate) async fn market_curve_inputs_for_round(
    state: &AppState,
    market_id: u64,
    round_id: u64,
) -> (
    crypto_projection::CashCurveVolumes,
    crypto_projection::CurveListedBestAsks,
) {
    let cash_volumes = crypto_projection::CashCurveVolumes {
        up: state
            .store
            .cash_trade_side_volume(market_id, round_id, "UP")
            .await,
        down: state
            .store
            .cash_trade_side_volume(market_id, round_id, "DOWN")
            .await,
    };
    let listed_best_asks =
        listed_best_asks_for_curve(state.store.listed_cash_asks(market_id, round_id).await);
    (cash_volumes, listed_best_asks)
}

fn listed_best_asks_for_curve(asks: Vec<TicketRow>) -> crypto_projection::CurveListedBestAsks {
    let mut best = crypto_projection::CurveListedBestAsks::default();

    for ask in asks {
        let Some(price) = ask.listed_price else {
            continue;
        };

        match ask.outcome_id {
            0 if best.up.is_none_or(|current| price < current) => best.up = Some(price),
            1 if best.down.is_none_or(|current| price < current) => best.down = Some(price),
            _ => {}
        }
    }

    best
}
