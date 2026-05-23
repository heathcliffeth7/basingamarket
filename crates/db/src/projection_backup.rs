use std::{
    fmt::Write,
    path::{Path, PathBuf},
    process::Command,
};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::fs;

use crate::{CashProjectionSnapshot, DbError};

const PROJECTION_BACKUP_MANIFEST_VERSION: u32 = 1;
const PROJECTION_BACKUP_SET_RETENTION: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionBackupKind {
    Manual,
    Startup,
}

impl ProjectionBackupKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::Startup => "startup",
        }
    }

    fn directory_name(self) -> &'static str {
        self.as_str()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProjectionBackupStatus {
    Healthy,
    Suspicious,
}

impl ProjectionBackupStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Healthy => "healthy",
            Self::Suspicious => "suspicious",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectionBackupCounts {
    pub profiles: usize,
    pub cash_balances: usize,
    pub busdc_mints: usize,
    pub cash_trade_reservations: usize,
    pub cash_trades: usize,
    pub cash_bids: usize,
    pub cash_resales: usize,
    pub payout_claims: usize,
    pub cash_deposits: usize,
    pub sol_deposit_quotes: usize,
    pub sol_deposits: usize,
    pub transfer_deposit_quotes: usize,
    pub transfer_deposits: usize,
    pub cash_withdrawal_quotes: usize,
    pub cash_withdrawals: usize,
    pub account_history_entries: usize,
}

impl ProjectionBackupCounts {
    fn from_snapshot(snapshot: &CashProjectionSnapshot) -> Self {
        let mut counts = Self {
            profiles: snapshot.profiles.len(),
            cash_balances: snapshot.cash_balances.len(),
            busdc_mints: snapshot.busdc_mints.len(),
            cash_trade_reservations: snapshot.cash_trade_reservations.len(),
            cash_trades: snapshot.cash_trades.len(),
            cash_bids: snapshot.cash_bids.len(),
            cash_resales: snapshot.cash_resales.len(),
            payout_claims: snapshot.payout_claims.len(),
            cash_deposits: snapshot.cash_deposits.len(),
            sol_deposit_quotes: snapshot.sol_deposit_quotes.len(),
            sol_deposits: snapshot.sol_deposits.len(),
            transfer_deposit_quotes: snapshot.transfer_deposit_quotes.len(),
            transfer_deposits: snapshot.transfer_deposits.len(),
            cash_withdrawal_quotes: snapshot.cash_withdrawal_quotes.len(),
            cash_withdrawals: snapshot.cash_withdrawals.len(),
            account_history_entries: 0,
        };
        counts.account_history_entries = counts.cash_balances
            + counts.busdc_mints
            + counts.cash_trade_reservations
            + counts.cash_trades
            + counts.cash_bids
            + counts.cash_resales
            + counts.payout_claims
            + counts.cash_deposits
            + counts.sol_deposit_quotes
            + counts.sol_deposits
            + counts.transfer_deposit_quotes
            + counts.transfer_deposits
            + counts.cash_withdrawal_quotes
            + counts.cash_withdrawals;
        counts
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectionBackupGit {
    pub commit: Option<String>,
    pub dirty: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectionBackupManifest {
    pub version: u32,
    pub kind: ProjectionBackupKind,
    pub created_at: DateTime<Utc>,
    pub source_snapshot_path: String,
    pub backup_path: String,
    pub snapshot_file: String,
    pub snapshot_sha256: String,
    pub counts: ProjectionBackupCounts,
    pub status: ProjectionBackupStatus,
    pub warning: Option<String>,
    pub git: ProjectionBackupGit,
    pub copied_logs: Vec<String>,
    pub copied_automatic_backups: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectionBackupInspection {
    pub kind: String,
    pub created_at: Option<DateTime<Utc>>,
    pub path: String,
    pub snapshot_sha256: String,
    pub counts: ProjectionBackupCounts,
    pub status: ProjectionBackupStatus,
    pub warning: Option<String>,
}

pub async fn create_cash_projection_backup(
    path: impl AsRef<Path>,
    kind: ProjectionBackupKind,
) -> Result<Option<ProjectionBackupManifest>, DbError> {
    let path = path.as_ref();
    match fs::metadata(path).await {
        Ok(metadata) if metadata.is_file() => {}
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    }

    let bytes = fs::read(path).await?;
    let snapshot = serde_json::from_slice::<CashProjectionSnapshot>(&bytes)?;
    let created_at = Utc::now();
    let backup_path = projection_backup_set_path(path, kind, created_at)?;
    fs::create_dir_all(&backup_path).await?;

    let snapshot_file = snapshot_file_name(path)?;
    fs::write(backup_path.join(&snapshot_file), &bytes).await?;
    let copied_logs = copy_projection_logs(path, &backup_path).await?;
    let copied_automatic_backups = copy_automatic_projection_backups(path, &backup_path).await?;
    let counts = ProjectionBackupCounts::from_snapshot(&snapshot);
    let (status, warning) = backup_health(&counts);
    let manifest = ProjectionBackupManifest {
        version: PROJECTION_BACKUP_MANIFEST_VERSION,
        kind,
        created_at,
        source_snapshot_path: path.display().to_string(),
        backup_path: backup_path.display().to_string(),
        snapshot_file,
        snapshot_sha256: sha256_hex(&bytes),
        counts,
        status,
        warning,
        git: git_info(path),
        copied_logs,
        copied_automatic_backups,
    };

    let manifest_bytes = serde_json::to_vec_pretty(&manifest)?;
    fs::write(backup_path.join("manifest.json"), manifest_bytes).await?;
    prune_projection_backup_sets(path, kind).await?;
    Ok(Some(manifest))
}

pub async fn inspect_cash_projection_backups(
    path: impl AsRef<Path>,
) -> Result<Vec<ProjectionBackupInspection>, DbError> {
    let path = path.as_ref();
    let mut inspections = Vec::new();
    collect_automatic_backup_inspections(path, &mut inspections).await?;
    collect_manifest_backup_inspections(path, ProjectionBackupKind::Manual, &mut inspections)
        .await?;
    collect_manifest_backup_inspections(path, ProjectionBackupKind::Startup, &mut inspections)
        .await?;
    inspections.sort_by(|left, right| {
        left.created_at
            .cmp(&right.created_at)
            .then_with(|| left.path.cmp(&right.path))
    });
    Ok(inspections)
}

fn backup_health(counts: &ProjectionBackupCounts) -> (ProjectionBackupStatus, Option<String>) {
    if counts.profiles > 0 && counts.account_history_entries == 0 {
        return (
            ProjectionBackupStatus::Suspicious,
            Some(
                "snapshot has profiles but no balance, ledger, ticket, trade, claim, deposit, or withdrawal history"
                    .to_owned(),
            ),
        );
    }
    (ProjectionBackupStatus::Healthy, None)
}

async fn collect_automatic_backup_inspections(
    path: &Path,
    inspections: &mut Vec<ProjectionBackupInspection>,
) -> Result<(), DbError> {
    let backup_dir = projection_backup_root(path);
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
        if !is_automatic_projection_backup_name(path, &name)? {
            continue;
        }
        if let Some(inspection) =
            backup_inspection_from_snapshot_file("automatic", None, entry.path()).await?
        {
            inspections.push(inspection);
        }
    }
    Ok(())
}

async fn collect_manifest_backup_inspections(
    path: &Path,
    kind: ProjectionBackupKind,
    inspections: &mut Vec<ProjectionBackupInspection>,
) -> Result<(), DbError> {
    let backup_dir = projection_backup_root(path).join(kind.directory_name());
    let mut read_dir = match fs::read_dir(&backup_dir).await {
        Ok(read_dir) => read_dir,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };

    while let Some(entry) = read_dir.next_entry().await? {
        if !entry.file_type().await?.is_dir() {
            continue;
        }
        let manifest_path = entry.path().join("manifest.json");
        let bytes = match fs::read(&manifest_path).await {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
            Err(error) => return Err(error.into()),
        };
        let manifest = serde_json::from_slice::<ProjectionBackupManifest>(&bytes)?;
        inspections.push(ProjectionBackupInspection {
            kind: manifest.kind.as_str().to_owned(),
            created_at: Some(manifest.created_at),
            path: manifest.backup_path,
            snapshot_sha256: manifest.snapshot_sha256,
            counts: manifest.counts,
            status: manifest.status,
            warning: manifest.warning,
        });
    }
    Ok(())
}

async fn backup_inspection_from_snapshot_file(
    kind: &str,
    created_at: Option<DateTime<Utc>>,
    path: PathBuf,
) -> Result<Option<ProjectionBackupInspection>, DbError> {
    let bytes = match fs::read(&path).await {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    let snapshot = serde_json::from_slice::<CashProjectionSnapshot>(&bytes)?;
    let counts = ProjectionBackupCounts::from_snapshot(&snapshot);
    let (status, warning) = backup_health(&counts);
    Ok(Some(ProjectionBackupInspection {
        kind: kind.to_owned(),
        created_at,
        path: path.display().to_string(),
        snapshot_sha256: sha256_hex(&bytes),
        counts,
        status,
        warning,
    }))
}

async fn copy_projection_logs(
    snapshot_path: &Path,
    backup_path: &Path,
) -> Result<Vec<String>, DbError> {
    let Some(parent) = snapshot_path.parent() else {
        return Ok(Vec::new());
    };
    let mut read_dir = match fs::read_dir(parent).await {
        Ok(read_dir) => read_dir,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let logs_path = backup_path.join("logs");
    let mut copied = Vec::new();

    while let Some(entry) = read_dir.next_entry().await? {
        if !entry.file_type().await?.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !name.ends_with(".log") {
            continue;
        }
        fs::create_dir_all(&logs_path).await?;
        fs::copy(entry.path(), logs_path.join(name)).await?;
        copied.push(name.to_owned());
    }
    copied.sort();
    Ok(copied)
}

async fn copy_automatic_projection_backups(
    snapshot_path: &Path,
    backup_path: &Path,
) -> Result<Vec<String>, DbError> {
    let backup_dir = projection_backup_root(snapshot_path);
    let mut read_dir = match fs::read_dir(&backup_dir).await {
        Ok(read_dir) => read_dir,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let automatic_path = backup_path.join("automatic-backups");
    let mut copied = Vec::new();

    while let Some(entry) = read_dir.next_entry().await? {
        if !entry.file_type().await?.is_file() {
            continue;
        }
        let name = entry.file_name();
        let Some(name) = name.to_str() else {
            continue;
        };
        if !is_automatic_projection_backup_name(snapshot_path, name)? {
            continue;
        }
        fs::create_dir_all(&automatic_path).await?;
        fs::copy(entry.path(), automatic_path.join(name)).await?;
        copied.push(name.to_owned());
    }
    copied.sort();
    Ok(copied)
}

async fn prune_projection_backup_sets(
    path: &Path,
    kind: ProjectionBackupKind,
) -> Result<(), DbError> {
    let backup_dir = projection_backup_root(path).join(kind.directory_name());
    let prefix = projection_backup_set_prefix(path, kind)?;
    let mut entries = Vec::new();
    let mut read_dir = match fs::read_dir(&backup_dir).await {
        Ok(read_dir) => read_dir,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error.into()),
    };

    while let Some(entry) = read_dir.next_entry().await? {
        if !entry.file_type().await?.is_dir() {
            continue;
        }
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if name.starts_with(&prefix) {
            entries.push((name, entry.path()));
        }
    }

    if entries.len() <= PROJECTION_BACKUP_SET_RETENTION {
        return Ok(());
    }

    entries.sort_by(|left, right| left.0.cmp(&right.0));
    let remove_count = entries.len() - PROJECTION_BACKUP_SET_RETENTION;
    for (_, path) in entries.into_iter().take(remove_count) {
        fs::remove_dir_all(path).await?;
    }
    Ok(())
}

fn projection_backup_set_path(
    path: &Path,
    kind: ProjectionBackupKind,
    created_at: DateTime<Utc>,
) -> Result<PathBuf, DbError> {
    let timestamp = created_at.format("%Y%m%dT%H%M%S%9fZ");
    Ok(projection_backup_root(path)
        .join(kind.directory_name())
        .join(format!(
            "{}{}",
            projection_backup_set_prefix(path, kind)?,
            timestamp
        )))
}

fn projection_backup_set_prefix(
    path: &Path,
    kind: ProjectionBackupKind,
) -> Result<String, DbError> {
    Ok(format!("{}.{}.", snapshot_file_stem(path)?, kind.as_str()))
}

fn projection_backup_root(path: &Path) -> PathBuf {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("backups")
}

fn snapshot_file_name(path: &Path) -> Result<String, DbError> {
    path.file_name()
        .and_then(|value| value.to_str())
        .map(str::to_owned)
        .ok_or_else(|| DbError::Projection("cash snapshot path has no file name".to_owned()))
}

fn snapshot_file_stem(path: &Path) -> Result<String, DbError> {
    path.file_stem()
        .and_then(|value| value.to_str())
        .map(str::to_owned)
        .ok_or_else(|| DbError::Projection("cash snapshot path has no file stem".to_owned()))
}

fn is_automatic_projection_backup_name(path: &Path, name: &str) -> Result<bool, DbError> {
    let prefix = format!("{}.", snapshot_file_stem(path)?);
    let suffix = path
        .extension()
        .and_then(|value| value.to_str())
        .map(|suffix| format!(".{suffix}"));
    let suffix_matches = suffix
        .as_deref()
        .map(|suffix| name.ends_with(suffix))
        .unwrap_or(true);
    if !name.starts_with(&prefix) || !suffix_matches {
        return Ok(false);
    }
    let end = suffix
        .as_ref()
        .map(|suffix| name.len().saturating_sub(suffix.len()))
        .unwrap_or(name.len());
    let timestamp = &name[prefix.len()..end];
    Ok(timestamp
        .chars()
        .next()
        .map(|value| value.is_ascii_digit())
        .unwrap_or(false)
        && timestamp.contains('T'))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut output = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(&mut output, "{byte:02x}");
    }
    output
}

fn git_info(path: &Path) -> ProjectionBackupGit {
    let cwd = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let commit = git_command(cwd, &["rev-parse", "--short=12", "HEAD"]);
    let dirty = git_command(cwd, &["status", "--short"]).map(|output| !output.trim().is_empty());
    ProjectionBackupGit { commit, dirty }
}

fn git_command(cwd: &Path, args: &[&str]) -> Option<String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(cwd)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout)
        .ok()
        .map(|value| value.trim().to_owned())
        .filter(|value| !value.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{CashBalanceRow, ProfileRow};

    fn snapshot_with_profile_and_balance(now: DateTime<Utc>) -> CashProjectionSnapshot {
        CashProjectionSnapshot {
            version: 1,
            profiles: vec![ProfileRow {
                wallet_address: "wallet-1".to_owned(),
                username: Some("heathcliff".to_owned()),
                x_subject: None,
                x_username: None,
                x_display_name: None,
                x_avatar_url: None,
                x_verified_at: None,
                display_name: None,
                avatar_url: None,
                updated_at: now,
            }],
            cash_balances: vec![CashBalanceRow {
                wallet_address: "wallet-1".to_owned(),
                cash_balance: 42,
                updated_at: now,
            }],
            ..CashProjectionSnapshot::default()
        }
    }

    fn snapshot_with_profile_only(now: DateTime<Utc>) -> CashProjectionSnapshot {
        CashProjectionSnapshot {
            version: 1,
            profiles: vec![ProfileRow {
                wallet_address: "wallet-1".to_owned(),
                username: Some("heathcliff".to_owned()),
                x_subject: None,
                x_username: None,
                x_display_name: None,
                x_avatar_url: None,
                x_verified_at: None,
                display_name: None,
                avatar_url: None,
                updated_at: now,
            }],
            ..CashProjectionSnapshot::default()
        }
    }

    async fn write_snapshot(path: &Path, snapshot: &CashProjectionSnapshot) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).await.unwrap();
        }
        fs::write(path, serde_json::to_vec_pretty(snapshot).unwrap())
            .await
            .unwrap();
    }

    #[tokio::test]
    async fn projection_backup_creates_healthy_manifest_and_copies_context() {
        let root = std::env::temp_dir().join(format!(
            "basingamarket-projection-backup-{}",
            uuid::Uuid::new_v4()
        ));
        let path = root.join(".dev/projection-store.json");
        let now = Utc::now();
        write_snapshot(&path, &snapshot_with_profile_and_balance(now)).await;
        fs::write(root.join(".dev/site-api.log"), "api log")
            .await
            .unwrap();
        fs::create_dir_all(root.join(".dev/backups")).await.unwrap();
        fs::write(
            root.join(".dev/backups/projection-store.20000101T000000000000000Z.json"),
            serde_json::to_vec_pretty(&snapshot_with_profile_and_balance(now)).unwrap(),
        )
        .await
        .unwrap();

        let manifest = create_cash_projection_backup(&path, ProjectionBackupKind::Manual)
            .await
            .unwrap()
            .unwrap();

        assert_eq!(manifest.status, ProjectionBackupStatus::Healthy);
        assert_eq!(manifest.counts.profiles, 1);
        assert_eq!(manifest.counts.cash_balances, 1);
        assert_eq!(manifest.counts.account_history_entries, 1);
        assert_eq!(manifest.copied_logs, vec!["site-api.log"]);
        assert_eq!(
            manifest.copied_automatic_backups,
            vec!["projection-store.20000101T000000000000000Z.json"]
        );
        assert!(Path::new(&manifest.backup_path)
            .join("projection-store.json")
            .is_file());
        assert!(Path::new(&manifest.backup_path)
            .join("logs/site-api.log")
            .is_file());
        assert!(Path::new(&manifest.backup_path)
            .join("automatic-backups/projection-store.20000101T000000000000000Z.json")
            .is_file());
        assert!(Path::new(&manifest.backup_path)
            .join("manifest.json")
            .is_file());

        fs::remove_dir_all(root).await.unwrap();
    }

    #[tokio::test]
    async fn projection_backup_marks_profile_only_snapshot_suspicious() {
        let root = std::env::temp_dir().join(format!(
            "basingamarket-projection-backup-suspicious-{}",
            uuid::Uuid::new_v4()
        ));
        let path = root.join(".dev/projection-store.json");
        write_snapshot(&path, &snapshot_with_profile_only(Utc::now())).await;

        let manifest = create_cash_projection_backup(&path, ProjectionBackupKind::Manual)
            .await
            .unwrap()
            .unwrap();

        assert_eq!(manifest.status, ProjectionBackupStatus::Suspicious);
        assert_eq!(manifest.counts.profiles, 1);
        assert_eq!(manifest.counts.account_history_entries, 0);
        assert!(manifest.warning.unwrap().contains("no balance"));

        fs::remove_dir_all(root).await.unwrap();
    }

    #[tokio::test]
    async fn projection_backup_retains_latest_fifty_sets_without_evidence_churn() {
        let root = std::env::temp_dir().join(format!(
            "basingamarket-projection-backup-retention-{}",
            uuid::Uuid::new_v4()
        ));
        let path = root.join(".dev/projection-store.json");
        write_snapshot(&path, &snapshot_with_profile_and_balance(Utc::now())).await;
        let manual_dir = root.join(".dev/backups/manual");
        fs::create_dir_all(&manual_dir).await.unwrap();
        fs::write(
            manual_dir.join("projection-store.current.evidence.json"),
            "{}",
        )
        .await
        .unwrap();
        for index in 0..51 {
            fs::create_dir_all(manual_dir.join(format!(
                "projection-store.manual.20000101T0000{index:02}000000000Z"
            )))
            .await
            .unwrap();
        }

        create_cash_projection_backup(&path, ProjectionBackupKind::Manual)
            .await
            .unwrap()
            .unwrap();

        let mut matching_dirs = 0;
        let mut read_dir = fs::read_dir(&manual_dir).await.unwrap();
        while let Some(entry) = read_dir.next_entry().await.unwrap() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if entry.file_type().await.unwrap().is_dir()
                && name.starts_with("projection-store.manual.")
            {
                matching_dirs += 1;
            }
        }
        assert_eq!(matching_dirs, PROJECTION_BACKUP_SET_RETENTION);
        assert!(manual_dir
            .join("projection-store.current.evidence.json")
            .is_file());

        fs::remove_dir_all(root).await.unwrap();
    }

    #[tokio::test]
    async fn projection_backup_inspect_lists_manifest_and_automatic_backups() {
        let root = std::env::temp_dir().join(format!(
            "basingamarket-projection-backup-inspect-{}",
            uuid::Uuid::new_v4()
        ));
        let path = root.join(".dev/projection-store.json");
        let snapshot = snapshot_with_profile_and_balance(Utc::now());
        write_snapshot(&path, &snapshot).await;
        fs::create_dir_all(root.join(".dev/backups")).await.unwrap();
        fs::write(
            root.join(".dev/backups/projection-store.20000101T000000000000000Z.json"),
            serde_json::to_vec_pretty(&snapshot).unwrap(),
        )
        .await
        .unwrap();
        create_cash_projection_backup(&path, ProjectionBackupKind::Startup)
            .await
            .unwrap()
            .unwrap();

        let inspections = inspect_cash_projection_backups(&path).await.unwrap();

        assert!(inspections
            .iter()
            .any(|entry| entry.kind == "automatic"
                && entry.status == ProjectionBackupStatus::Healthy));
        assert!(inspections.iter().any(
            |entry| entry.kind == "startup" && entry.status == ProjectionBackupStatus::Healthy
        ));

        fs::remove_dir_all(root).await.unwrap();
    }
}
