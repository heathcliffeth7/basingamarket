use std::path::{Path, PathBuf};

use chrono::Utc;
use tokio::fs;

use crate::DbError;

use super::CASH_PROJECTION_BACKUP_RETENTION;

pub(super) async fn backup_existing_cash_projection_snapshot(path: &Path) -> Result<(), DbError> {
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
