use clap::{Parser, Subcommand};
use git_vault_storage::{
    Error, OperationState, PublicationState, StagingState, create_snapshot, init_vault,
    list_snapshots, operation_state, staging_operations, verify,
};
use std::{path::PathBuf, process};

#[derive(Debug, Parser)]
#[command(
    name = "git-vault",
    version,
    about = "Local-first GitHub backup and Forgejo recovery"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Create a new, empty vault or validate an existing one.
    Init {
        #[arg(long, value_name = "DIR")]
        vault: PathBuf,
    },
    /// Create or list local snapshots.
    Snapshot {
        #[command(subcommand)]
        command: SnapshotCommand,
    },
    /// Verify every snapshot, or one selected snapshot.
    Verify {
        #[arg(long, value_name = "DIR")]
        vault: PathBuf,
        #[arg(long, value_name = "ID")]
        snapshot: Option<String>,
    },
    /// Show snapshots and interrupted or active operations.
    Status {
        #[arg(long, value_name = "DIR")]
        vault: PathBuf,
    },
}

#[derive(Debug, Subcommand)]
enum SnapshotCommand {
    /// Capture a local directory into an immutable snapshot.
    Create {
        #[arg(long, value_name = "DIR")]
        source: PathBuf,
        #[arg(long, value_name = "DIR")]
        vault: PathBuf,
    },
    /// List snapshot IDs without claiming they have been verified.
    List {
        #[arg(long, value_name = "DIR")]
        vault: PathBuf,
    },
}

fn main() {
    let cli = Cli::parse();
    if let Err((code, message)) = run(cli) {
        eprintln!("{message}");
        process::exit(code);
    }
}

fn run(cli: Cli) -> std::result::Result<(), (i32, String)> {
    match cli.command {
        Command::Init { vault } => {
            init_vault(&vault).map_err(map_error)?;
            println!("Initialized vault");
            Ok(())
        }
        Command::Snapshot { command } => match command {
            SnapshotCommand::Create { source, vault } => {
                let result = create_snapshot(&source, &vault).map_err(map_error)?;
                match result.state {
                    PublicationState::Published => {
                        println!("Created snapshot {}", result.id);
                        Ok(())
                    }
                    PublicationState::PublishedWithUncertainDurability => Err((
                        4,
                        format!(
                            "snapshot {} is published, but durability is uncertain: {}",
                            result.id,
                            result
                                .durability_detail
                                .unwrap_or_else(|| "sync failed".into())
                        ),
                    )),
                }
            }
            SnapshotCommand::List { vault } => {
                for id in list_snapshots(&vault).map_err(map_error)? {
                    println!("{id}");
                }
                Ok(())
            }
        },
        Command::Verify { vault, snapshot } => {
            let reports = verify(&vault, snapshot.as_deref()).map_err(map_error)?;
            let mut failed = false;
            for (id, report) in reports {
                failed |= !report.is_clean();
                println!(
                    "{id}: verified {}, checked {}, damaged {}, extra {}",
                    report.verified,
                    report.checked,
                    report.damaged.len(),
                    report.extra.len()
                );
                for path in report.damaged {
                    println!("  damaged/missing: {path}");
                }
                for path in report.extra {
                    println!("  unexpected: {path}");
                }
            }
            if failed {
                Err((
                    3,
                    "verification found snapshot damage or unexpected files".into(),
                ))
            } else {
                Ok(())
            }
        }
        Command::Status { vault } => {
            let snapshots = list_snapshots(&vault).map_err(map_error)?;
            let staging = staging_operations(&vault).map_err(map_error)?;
            println!("Published snapshots: {}", snapshots.len());
            for id in snapshots {
                println!("  {id}");
            }
            println!("Staging operations: {}", staging.len());
            for operation in staging {
                let state = match operation.state {
                    StagingState::Active => "active",
                    StagingState::Interrupted => "interrupted; preserved for inspection",
                };
                println!("  {} ({state})", operation.id);
            }
            match operation_state(&vault).map_err(map_error)? {
                OperationState::None => {}
                OperationState::Active { id } => println!("Active vault operation: {id}"),
                OperationState::Interrupted { id } => {
                    println!("Stale operation lock: {id} (manual recovery required)")
                }
                OperationState::Unknown => {
                    println!("Operation lock is unreadable; state is unknown")
                }
            }
            Ok(())
        }
    }
}

fn map_error(error: Error) -> (i32, String) {
    let code = match &error {
        Error::Invalid(_) => 2,
        Error::Corrupt(_) => 3,
        Error::EmptyVault | Error::SnapshotNotFound(_) => 4,
        Error::Busy(_) | Error::StaleLock(_) | Error::Io(_) => 5,
    };
    (code, error.to_string())
}
