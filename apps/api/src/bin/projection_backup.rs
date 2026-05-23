use std::path::PathBuf;

use basingamarket_db::{
    create_cash_projection_backup, inspect_cash_projection_backups, ProjectionBackupInspection,
    ProjectionBackupKind, ProjectionBackupManifest, ProjectionBackupStatus,
};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let args = parse_args(std::env::args().skip(1))?;
    match args.command {
        Command::Backup => run_backup(args).await,
        Command::Inspect => run_inspect(args).await,
    }
}

async fn run_backup(args: Args) -> anyhow::Result<()> {
    let Some(manifest) =
        create_cash_projection_backup(&args.snapshot, ProjectionBackupKind::Manual).await?
    else {
        anyhow::bail!(
            "projection snapshot not found at {}",
            args.snapshot.display()
        );
    };

    if args.json {
        println!("{}", serde_json::to_string_pretty(&manifest)?);
    } else {
        print_backup_manifest(&manifest);
    }

    if manifest.status == ProjectionBackupStatus::Suspicious {
        std::process::exit(2);
    }
    Ok(())
}

async fn run_inspect(args: Args) -> anyhow::Result<()> {
    let inspections = inspect_cash_projection_backups(&args.snapshot).await?;
    if args.json {
        println!("{}", serde_json::to_string_pretty(&inspections)?);
    } else {
        print_backup_inspections(&inspections);
    }
    Ok(())
}

fn print_backup_manifest(manifest: &ProjectionBackupManifest) {
    println!("projection backup: {}", manifest.backup_path);
    println!("status: {}", manifest.status.as_str());
    println!("snapshot_sha256: {}", manifest.snapshot_sha256);
    println!(
        "counts: profiles={} cash_balances={} account_history_entries={}",
        manifest.counts.profiles,
        manifest.counts.cash_balances,
        manifest.counts.account_history_entries
    );
    println!("logs_copied: {}", manifest.copied_logs.len());
    println!(
        "automatic_backups_copied: {}",
        manifest.copied_automatic_backups.len()
    );
    if let Some(warning) = &manifest.warning {
        eprintln!("warning: {warning}");
    }
}

fn print_backup_inspections(inspections: &[ProjectionBackupInspection]) {
    if inspections.is_empty() {
        println!("no projection backups found");
        return;
    }
    for inspection in inspections {
        let created_at = inspection
            .created_at
            .map(|value| value.to_rfc3339())
            .unwrap_or_else(|| "-".to_owned());
        println!(
            "{}\t{}\tprofiles={}\tcash_balances={}\thistory={}\tsha256={}\t{}\t{}",
            inspection.kind,
            created_at,
            inspection.counts.profiles,
            inspection.counts.cash_balances,
            inspection.counts.account_history_entries,
            inspection.snapshot_sha256,
            inspection.status.as_str(),
            inspection.path
        );
        if let Some(warning) = &inspection.warning {
            println!("warning\t{}\t{}", inspection.path, warning);
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Command {
    Backup,
    Inspect,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Args {
    command: Command,
    snapshot: PathBuf,
    json: bool,
}

fn parse_args(args: impl IntoIterator<Item = String>) -> anyhow::Result<Args> {
    let mut args = args.into_iter();
    let command = match args.next().as_deref() {
        Some("backup") => Command::Backup,
        Some("inspect") => Command::Inspect,
        Some("--help") | Some("-h") | None => {
            print_help();
            std::process::exit(0);
        }
        Some(other) => anyhow::bail!("unknown command {other:?}; expected backup or inspect"),
    };
    let mut snapshot = projection_store_path_from_env();
    let mut json = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--snapshot" => {
                let Some(value) = args.next() else {
                    anyhow::bail!("--snapshot requires a path");
                };
                snapshot = PathBuf::from(value);
            }
            "--json" => json = true,
            "--help" | "-h" => {
                print_help();
                std::process::exit(0);
            }
            other => anyhow::bail!("unknown option {other:?}"),
        }
    }

    Ok(Args {
        command,
        snapshot,
        json,
    })
}

fn projection_store_path_from_env() -> PathBuf {
    std::env::var("PROJECTION_STORE_PATH")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".dev/projection-store.json"))
}

fn print_help() {
    println!(
        "usage:\n  projection-backup backup [--snapshot PATH] [--json]\n  projection-backup inspect [--snapshot PATH] [--json]"
    );
}
