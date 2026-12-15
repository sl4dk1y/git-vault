use std::{
    fs,
    path::Path,
    process::{Command, Output},
};
use tempfile::tempdir;

fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_git-vault"))
        .args(args)
        .output()
        .expect("CLI should start")
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[track_caller]
fn assert_published(output: &std::process::Output) {
    let published_with_uncertain_durability = cfg!(windows)
        && output.status.code() == Some(4)
        && text(&output.stderr).contains("is published, but durability is uncertain");
    assert!(
        output.status.success() || published_with_uncertain_durability,
        "{}",
        text(&output.stderr)
    );
}

fn snapshot_id(output: &std::process::Output) -> String {
    let output = if output.status.success() {
        text(&output.stdout)
    } else {
        text(&output.stderr)
    };
    output
        .split_whitespace()
        .find(|token| token.len() == 36 && token.matches('-').count() == 4)
        .expect("snapshot ID in command output")
        .to_owned()
}

fn init(vault: &Path) {
    let output = cli(&["init", "--vault", vault.to_str().unwrap()]);
    assert!(output.status.success(), "{}", text(&output.stderr));
}

#[test]
fn root_and_subcommand_help_are_available() {
    let root = cli(&["--help"]);
    assert!(root.status.success());
    assert!(text(&root.stdout).contains("Usage: git-vault"));
    for args in [
        vec!["init", "--help"],
        vec!["snapshot", "--help"],
        vec!["snapshot", "create", "--help"],
        vec!["verify", "--help"],
        vec!["restore", "--help"],
        vec!["status", "--help"],
        vec!["git", "--help"],
        vec!["git", "backup", "--help"],
        vec!["git", "restore", "--help"],
    ] {
        let output = cli(&args);
        assert!(
            output.status.success(),
            "{args:?}: {}",
            text(&output.stderr)
        );
        assert!(!output.stdout.is_empty());
    }
}

#[test]
fn duplicate_missing_and_inapplicable_arguments_are_rejected() {
    let temp = tempdir().unwrap();
    let vault = temp.path().join("vault");
    for args in [
        vec!["init", "--vault", "one", "--vault", "two"],
        vec!["init", "--vault"],
        vec![
            "snapshot", "create", "--source", "source", "--vault", "vault", "--vault", "other",
        ],
        vec!["snapshot", "list", "--vault", "vault", "--source", "source"],
        vec!["not-a-command"],
    ] {
        let output = cli(&args);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{args:?}: {}",
            text(&output.stderr)
        );
    }
    assert!(!vault.exists());
}

#[test]
fn verify_missing_and_empty_vaults_have_distinct_nonzero_results() {
    let temp = tempdir().unwrap();
    let missing = temp.path().join("missing");
    let output = cli(&["verify", "--vault", missing.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(2));
    assert!(text(&output.stderr).contains("missing or unavailable"));

    let vault = temp.path().join("vault");
    init(&vault);
    let output = cli(&["verify", "--vault", vault.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(4));
    assert!(text(&output.stderr).contains("no snapshots to verify"));
    assert!(output.stdout.is_empty());
}

#[test]
fn verify_success_is_based_on_real_file_checks_and_damage_exits_three() {
    let temp = tempdir().unwrap();
    let source = temp.path().join("source");
    let vault = temp.path().join("vault");
    fs::create_dir(&source).unwrap();
    fs::write(source.join("file"), "contents").unwrap();
    init(&vault);
    let output = cli(&[
        "snapshot",
        "create",
        "--source",
        source.to_str().unwrap(),
        "--vault",
        vault.to_str().unwrap(),
    ]);
    assert_published(&output);
    let id = snapshot_id(&output);
    let output = cli(&[
        "verify",
        "--vault",
        vault.to_str().unwrap(),
        "--snapshot",
        &id,
    ]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(text(&output.stdout).contains("verified true, checked 1, damaged 0, extra 0"));

    fs::write(
        vault.join("snapshots").join(id).join("data/file"),
        "tampered",
    )
    .unwrap();
    let output = cli(&["verify", "--vault", vault.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(3));
    assert!(text(&output.stdout).contains("damaged/missing: file"));
    assert!(text(&output.stderr).contains("verification found snapshot damage"));
}

#[test]
fn stdout_and_stderr_are_separated_for_runtime_errors() {
    let temp = tempdir().unwrap();
    let output = cli(&[
        "status",
        "--vault",
        temp.path().join("missing").to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    assert!(!output.stderr.is_empty());
}

#[test]
fn local_restore_dry_run_and_publish_are_no_clobber() {
    let temp = tempdir().unwrap();
    let source = temp.path().join("source");
    let vault = temp.path().join("vault");
    let destination = temp.path().join("restored");
    fs::create_dir_all(source.join("nested")).unwrap();
    fs::write(source.join("manifest.json"), "user content").unwrap();
    fs::write(source.join("nested/данные.txt"), "value").unwrap();
    init(&vault);
    let output = cli(&[
        "snapshot",
        "create",
        "--source",
        source.to_str().unwrap(),
        "--vault",
        vault.to_str().unwrap(),
    ]);
    assert_published(&output);
    let id = snapshot_id(&output);

    let output = cli(&[
        "restore",
        "--vault",
        vault.to_str().unwrap(),
        "--snapshot",
        &id,
        "--destination",
        destination.to_str().unwrap(),
        "--dry-run",
    ]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(!destination.exists());

    let output = cli(&[
        "restore",
        "--vault",
        vault.to_str().unwrap(),
        "--snapshot",
        &id,
        "--destination",
        destination.to_str().unwrap(),
    ]);
    assert_published(&output);
    assert_eq!(
        fs::read(destination.join("manifest.json")).unwrap(),
        b"user content"
    );
    assert_eq!(
        fs::read(destination.join("nested/данные.txt")).unwrap(),
        b"value"
    );

    let output = cli(&[
        "restore",
        "--vault",
        vault.to_str().unwrap(),
        "--snapshot",
        &id,
        "--destination",
        destination.to_str().unwrap(),
    ]);
    assert_eq!(output.status.code(), Some(2));
    assert_eq!(
        fs::read(destination.join("manifest.json")).unwrap(),
        b"user content"
    );
}

fn git_command(repository: &Path, global_config: &Path, arguments: &[&str]) -> Output {
    let mut command = Command::new("git");
    command
        .args(arguments)
        .current_dir(repository)
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap_or_default())
        .env("HOME", repository)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", global_config)
        .env("GIT_TERMINAL_PROMPT", "0");
    #[cfg(windows)]
    if let Some(system_root) = std::env::var_os("SYSTEMROOT") {
        command.env("SYSTEMROOT", system_root);
    }
    command.output().unwrap()
}

#[test]
fn git_cli_backup_verify_and_restore_round_trip() {
    let temp = tempdir().unwrap();
    let repository = temp.path().join("repository with spaces Ω");
    let vault = temp.path().join("vault");
    let destination = temp.path().join("restored mirror");
    let global_config = temp.path().join("empty.gitconfig");
    fs::write(&global_config, "").unwrap();
    fs::create_dir(&repository).unwrap();
    let output = git_command(
        &repository,
        &global_config,
        &["init", "--quiet", "--initial-branch=main"],
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    fs::write(repository.join("code.rs"), "fn main() {}\n").unwrap();
    let output = git_command(&repository, &global_config, &["add", "-A"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    let output = git_command(
        &repository,
        &global_config,
        &[
            "-c",
            "user.name=CLI Test",
            "-c",
            "user.email=test@example.invalid",
            "commit",
            "--quiet",
            "-m",
            "initial",
        ],
    );
    assert!(output.status.success(), "{}", text(&output.stderr));
    let output = git_command(&repository, &global_config, &["branch", "secondary"]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    init(&vault);

    let output = cli(&[
        "git",
        "backup",
        "--repo",
        repository.to_str().unwrap(),
        "--vault",
        vault.to_str().unwrap(),
    ]);
    assert_published(&output);
    let id = snapshot_id(&output);
    let output = cli(&[
        "verify",
        "--vault",
        vault.to_str().unwrap(),
        "--snapshot",
        &id,
    ]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(text(&output.stdout).contains("Git bundle: valid"));

    let output = cli(&[
        "git",
        "restore",
        "--vault",
        vault.to_str().unwrap(),
        "--snapshot",
        &id,
        "--destination",
        destination.to_str().unwrap(),
        "--dry-run",
    ]);
    assert!(output.status.success(), "{}", text(&output.stderr));
    assert!(!destination.exists());
    let output = cli(&[
        "git",
        "restore",
        "--vault",
        vault.to_str().unwrap(),
        "--snapshot",
        &id,
        "--destination",
        destination.to_str().unwrap(),
    ]);
    assert_published(&output);
    let output = git_command(
        &destination,
        &global_config,
        &["rev-parse", "--is-bare-repository"],
    );
    assert!(output.status.success());
    assert_eq!(text(&output.stdout).trim(), "true");
}

#[test]
fn github_cli_is_strict_and_anonymous_status_is_explicit() {
    let binary = env!("CARGO_BIN_EXE_git-vault");
    let status = Command::new(binary)
        .env_remove("GIT_VAULT_GITHUB_TOKEN")
        .args(["github", "auth", "status"])
        .output()
        .unwrap();
    assert!(status.status.success());
    assert!(String::from_utf8_lossy(&status.stdout).contains("Anonymous"));
    let invalid = Command::new(binary)
        .env_remove("GIT_VAULT_GITHUB_TOKEN")
        .args(["github", "repo", "show", "--repo", "../bad"])
        .output()
        .unwrap();
    assert_eq!(invalid.status.code(), Some(2));
    assert!(invalid.stdout.is_empty());
    assert!(
        !cli(&["github", "auth", "status", "--token", "test-only"])
            .status
            .success()
    );
}
