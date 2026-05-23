# Projection Rebuild Runbook

This runbook covers the current devnet/local projection flow first. The API uses an
in-memory projection store and can persist a snapshot at `.dev/projection-store.json`.
Production database/event-bus steps are listed separately at the end.

## Current Devnet Snapshot Flow

1. Stop the API process so it cannot write a new snapshot while you inspect state.
2. Preserve the current snapshot with a manifest-backed backup:

   ```bash
   cargo run -p basingamarket-api --bin projection-backup -- backup
   ```

   If this reports `suspicious`, keep it as evidence but do not use it as the healthy restore
   point.

3. Inspect available backups before choosing a restore source:

   ```bash
   cargo run -p basingamarket-api --bin projection-backup -- inspect
   ```

4. If the file is missing, empty, or intentionally reset, start the API and let it create a
   fresh projection snapshot.
5. If fixture replay is the desired baseline, run:

   ```bash
   cargo run -p basingamarket-indexer -- replay-fixture
   ```

6. Restart the API:

   ```bash
   cd apps/web
   npm run dev:api
   ```

7. Verify health and chain status:

   ```bash
   curl http://127.0.0.1:8080/health/ready
   curl http://127.0.0.1:8080/chain/status
   ```

8. Verify public read endpoints:

   ```bash
   curl http://127.0.0.1:8080/markets
   curl http://127.0.0.1:8080/markets/<id>
   curl http://127.0.0.1:8080/markets/<id>/curve
   curl http://127.0.0.1:8080/markets/<id>/rounds
   curl http://127.0.0.1:8080/markets/<id>/canvas
   ```

9. Start the web app and confirm the UI no longer shows stale projection state:

   ```bash
   cd apps/web
   npm run dev:web
   ```

## When To Reset Instead Of Repair

Reset local projection state only when:

- The snapshot is test/demo data.
- No real devnet signatures need to be preserved.
- You have created a manifest-backed backup with
  `cargo run -p basingamarket-api --bin projection-backup -- backup`.
- The UI can clearly show mock fallback while projection state is rebuilt.

Do not edit BUSDC balances, BUSDC mint history, withdrawals, ticket ownership, listings,
bids, or resale records by hand to hide a failed transaction. Preserve the request/signature
context and repair through API/admin flows.

Normal API snapshot writes are guarded against replacing existing account history with an empty
or partial in-memory projection. If this guard fails, stop the API and inspect the current
snapshot/backups instead of deleting rows to force a write.

## Projection Backup Policy

- API startup creates `.dev/backups/startup/projection-store.startup.<timestamp>/` before any
  snapshot persist path runs.
- Manual backups use `.dev/backups/manual/projection-store.manual.<timestamp>/` and copy the
  snapshot, `.dev/*.log`, current automatic snapshot files, and `manifest.json`.
- Manual and startup backup folders retain the newest 50 matching generated folders. Evidence
  files or directories that do not match the generated folder prefix are left alone.
- A backup is marked `suspicious` when profiles exist but all balance/history fields are empty.
  Treat suspicious backups as evidence, not recovery points.

## Restoring Lost Local Account History

Use this only when a profile metadata write or local snapshot mistake appears to have hidden
BUSDC balance, ticket history, profile activity, listings, bids, resales, or claims.

1. Stop the API.
2. Preserve both the current snapshot and all automatic backups:

   ```bash
   cargo run -p basingamarket-api --bin projection-backup -- backup
   cargo run -p basingamarket-api --bin projection-backup -- inspect
   ```

3. If an older healthy automatic, startup, or manual backup contains the correct account history,
   restore only the non-profile projection fields from that backup and keep the current `profiles`
   array.
4. If no backup has the history, restore only from verified mint/deposit/trade/resale/withdrawal
   signatures using the existing API/admin repair flow.
5. Do not write balances, mint history, deposits, trades, ticket ownership, bids, resales,
   withdrawals, or claims from a stated amount alone.
6. After repair, restart the API and verify:

   ```bash
   curl http://127.0.0.1:8080/profiles/<wallet>/cash
   curl http://127.0.0.1:8080/profiles/<wallet>/tickets
   curl http://127.0.0.1:8080/profiles/<wallet>/activity
   cargo test -p basingamarket-api profile_username_update
   cargo test -p basingamarket-db projection_backup
   cargo test -p basingamarket-db cash_snapshot
   ```

## Production Target Flow

When PostgreSQL/NATS/Redis are enabled for production, the rebuild flow should be:

1. Pause indexer writes for the affected program and cluster.
2. Confirm canonical raw events cover the intended slot range.
3. Snapshot current projection tables.
4. Truncate only derived projection tables, not raw event history.
5. Replay canonical raw events ordered by slot, signature, instruction index, and event index.
6. Recompute market signals, BUSDC balances, mint history, secondary resale state, and
   canvas projections from rebuilt round/ticket state.
7. Recompute the indexer cursor from the highest replayed canonical slot and last signature.
8. Flush Redis cache keys for the affected version/prefix.
9. Publish reconciliation deltas through the durable event bus.
10. Resume indexer writes.
11. Watch indexer lag, round open/resolve delay, API 5xx, settlement errors, and render failures.
