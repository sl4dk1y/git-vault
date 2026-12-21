mod remote;

use clap::{Parser, Subcommand};
use git_vault_git::{
    Error as GitError, backup_repository, restore_repository, verify_snapshot_bundle,
};
use git_vault_storage::{
    Error, OperationState, PublicationState, RestoreState, StagingState, create_github_snapshot,
    create_snapshot, init_vault, list_snapshots, operation_state, restore_snapshot,
    staging_operations, verify,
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
    /// Create or restore full local Git bundles.
    Git {
        #[command(subcommand)]
        command: GitCommand,
    },
    /// Read GitHub metadata without modifying GitHub.
    Github {
        #[command(subcommand)]
        command: GithubCommand,
    },
    /// Restore a verified snapshot into a new directory.
    Restore {
        #[arg(long, value_name = "DIR")]
        vault: PathBuf,
        #[arg(long, value_name = "ID")]
        snapshot: String,
        #[arg(long, value_name = "DIR")]
        destination: PathBuf,
        #[arg(long)]
        dry_run: bool,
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

#[derive(Debug, Subcommand)]
enum GitCommand {
    /// Back up a local Git repository into a self-contained bundle snapshot.
    Backup {
        #[arg(long, value_name = "DIR")]
        repo: PathBuf,
        #[arg(long, value_name = "DIR")]
        vault: PathBuf,
    },
    /// Restore a verified Git bundle as a new bare mirror repository.
    Restore {
        #[arg(long, value_name = "DIR")]
        vault: PathBuf,
        #[arg(long, value_name = "ID")]
        snapshot: String,
        #[arg(long, value_name = "DIR")]
        destination: PathBuf,
        #[arg(long)]
        dry_run: bool,
    },
}

#[derive(Debug, Subcommand)]
enum GithubCommand {
    /// Capture a GitHub repository, metadata and release assets in one snapshot.
    Backup {
        #[arg(long, value_name = "OWNER/REPOSITORY")]
        repo: String,
        #[arg(long, value_name = "DIR")]
        vault: PathBuf,
    },
    /// Restore a unified snapshot locally.
    Restore {
        #[arg(long, value_name = "DIR")]
        vault: PathBuf,
        #[arg(long, value_name = "ID")]
        snapshot: String,
        #[arg(long, value_name = "DIR")]
        destination: PathBuf,
        #[arg(long)]
        dry_run: bool,
    },
    /// Inspect authentication.
    Auth {
        #[command(subcommand)]
        command: AuthCommand,
    },
    /// List repositories visible to the authenticated user.
    Repos {
        #[command(subcommand)]
        command: ReposCommand,
    },
    /// Show repository metadata.
    Repo {
        #[command(subcommand)]
        command: RepoCommand,
    },
    /// Export a repository's metadata to a local vault.
    Metadata {
        #[command(subcommand)]
        command: MetadataCommand,
    },
}

#[derive(Debug, Subcommand)]
enum AuthCommand {
    Status,
}

#[derive(Debug, Subcommand)]
enum ReposCommand {
    List,
}

#[derive(Debug, Subcommand)]
enum RepoCommand {
    Show {
        #[arg(long, value_name = "OWNER/REPOSITORY")]
        repo: String,
    },
}

#[derive(Debug, Subcommand)]
enum MetadataCommand {
    Backup {
        #[arg(long, value_name = "OWNER/REPOSITORY")]
        repo: String,
        #[arg(long, value_name = "DIR")]
        vault: PathBuf,
    },
}

fn github(command: GithubCommand) -> std::result::Result<(), (i32, String)> {
    let command = match command {
        GithubCommand::Restore {
            vault,
            snapshot,
            destination,
            dry_run,
        } => {
            let result =
                git_vault_git::restore_remote_repository(&vault, &snapshot, &destination, dry_run)
                    .map_err(map_git_error)?;
            match result.state {
                RestoreState::DryRunReady => {
                    println!("Dry run: unified snapshot {snapshot} can be restored")
                }
                RestoreState::Published => println!(
                    "Restored unified snapshot {snapshot} to {}",
                    destination.display()
                ),
                RestoreState::PublishedWithUncertainDurability => {
                    return Err((
                        4,
                        format!(
                            "restore published with uncertain durability: {}",
                            destination.display()
                        ),
                    ));
                }
            }
            return Ok(());
        }
        other => other,
    };
    let client = git_vault_github::Client::from_environment().map_err(map_github_error)?;
    match command {
        GithubCommand::Restore { .. } => unreachable!(),
        GithubCommand::Backup { repo, vault } => return remote::backup(&client, &repo, &vault),
        GithubCommand::Auth {
            command: AuthCommand::Status,
        } => match client.identity().map_err(map_github_error)? {
            Some(login) => println!("Authenticated as {login}"),
            None => println!("Anonymous access (public repositories only)"),
        },
        GithubCommand::Repos {
            command: ReposCommand::List,
        } => {
            let repos = client.repositories().map_err(map_github_error)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&repos)
                    .map_err(|_| (5, "serialization failed".into()))?
            );
        }
        GithubCommand::Repo {
            command: RepoCommand::Show { repo },
        } => {
            let repo = client.repository(&repo).map_err(map_github_error)?;
            println!(
                "{}",
                serde_json::to_string_pretty(&repo)
                    .map_err(|_| (5, "serialization failed".into()))?
            );
        }
        GithubCommand::Metadata {
            command: MetadataCommand::Backup { repo, vault },
        } => {
            let export = client.export(&repo).map_err(map_github_error)?;
            let result = create_github_snapshot(
                &vault,
                &export.document,
                &export.pages,
                &export.started_at,
                &export.completed_at,
            )
            .map_err(map_error)?;
            match result.state {
                PublicationState::Published => {
                    println!("Created complete GitHub metadata snapshot {}", result.id)
                }
                PublicationState::PublishedWithUncertainDurability => {
                    return Err((
                        4,
                        format!(
                            "GitHub snapshot {} is published, but durability is uncertain: {}",
                            result.id,
                            result
                                .durability_detail
                                .unwrap_or_else(|| "sync failed".into())
                        ),
                    ));
                }
            }
        }
    }
    Ok(())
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
        Command::Github { command } => github(command),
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
                let clean = report.is_clean();
                failed |= !clean;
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
                if clean && verify_snapshot_bundle(&vault, &id).map_err(map_git_error)? {
                    println!("  Git bundle: valid");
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
        Command::Git { command } => match command {
            GitCommand::Backup { repo, vault } => {
                let result = backup_repository(&repo, &vault).map_err(map_git_error)?;
                match result.state {
                    PublicationState::Published => {
                        println!("Created Git bundle snapshot {}", result.id);
                        Ok(())
                    }
                    PublicationState::PublishedWithUncertainDurability => Err((
                        4,
                        format!(
                            "Git snapshot {} is published, but durability is uncertain: {}",
                            result.id,
                            result
                                .durability_detail
                                .unwrap_or_else(|| "sync failed".into())
                        ),
                    )),
                }
            }
            GitCommand::Restore {
                vault,
                snapshot,
                destination,
                dry_run,
            } => {
                let result = restore_repository(&vault, &snapshot, &destination, dry_run)
                    .map_err(map_git_error)?;
                match result.state {
                    RestoreState::DryRunReady => {
                        println!(
                            "Dry run: Git snapshot {snapshot} has {} refs ({}) and can be restored to {}",
                            result.refs,
                            result.object_format,
                            destination.display()
                        );
                        Ok(())
                    }
                    RestoreState::Published => {
                        println!(
                            "Restored Git snapshot {snapshot}: {} refs ({}) to {}",
                            result.refs,
                            result.object_format,
                            destination.display()
                        );
                        Ok(())
                    }
                    RestoreState::PublishedWithUncertainDurability => Err((
                        4,
                        format!(
                            "Git restore is published, but durability is uncertain for {}",
                            destination.display()
                        ),
                    )),
                }
            }
        },
        Command::Restore {
            vault,
            snapshot,
            destination,
            dry_run,
        } => {
            let result =
                restore_snapshot(&vault, &snapshot, &destination, dry_run).map_err(map_error)?;
            match result.state {
                RestoreState::DryRunReady => {
                    println!(
                        "Dry run: snapshot {snapshot} is clean; {} files ({} bytes) can be restored to {}",
                        result.files,
                        result.bytes,
                        destination.display()
                    );
                    Ok(())
                }
                RestoreState::Published => {
                    println!(
                        "Restored snapshot {snapshot}: {} files ({} bytes) to {}",
                        result.files,
                        result.bytes,
                        destination.display()
                    );
                    Ok(())
                }
                RestoreState::PublishedWithUncertainDurability => Err((
                    4,
                    format!(
                        "restore is published, but durability is uncertain: {}",
                        result
                            .durability_detail
                            .unwrap_or_else(|| "sync failed".into())
                    ),
                )),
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

fn map_git_error(error: GitError) -> (i32, String) {
    match error {
        GitError::Storage(error) => map_error(error),
        GitError::Invalid(message) => (2, format!("invalid Git input: {message}")),
        GitError::Corrupt(message) => (3, format!("corrupt Git snapshot: {message}")),
        GitError::Git(message) => (5, format!("Git operation failed: {message}")),
        GitError::Io(error) => (5, format!("I/O error: {error}")),
    }
}

fn map_github_error(error: git_vault_github::Error) -> (i32, String) {
    use git_vault_github::Error as E;
    let code = match error {
        E::InvalidInput | E::InvalidToken => 2,
        E::MissingToken | E::Unauthorized | E::Forbidden | E::NotFound => 6,
        E::RateLimited { .. } | E::RetryExhausted => 7,
        _ => 5,
    };
    (code, error.to_string())
}
