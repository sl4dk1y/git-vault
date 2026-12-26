//! Offline Git bundle backup and bare mirror restoration using the system Git.
use git_vault_storage::{
    self as storage, GitHead, GitRef, GitSnapshotMetadata, RestoreState, SnapshotCreation,
};
use std::{
    collections::BTreeMap,
    env,
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::{self, Read},
    path::{Path, PathBuf},
    process::{Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

mod process;

const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_CAPTURE_BYTES: usize = 32 * 1024 * 1024;
const MAX_ERROR_BYTES: usize = 16 * 1024;

#[derive(Debug)]
pub enum Error {
    Storage(storage::Error),
    Invalid(String),
    Corrupt(String),
    Git(String),
    Io(io::Error),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Storage(error) => error.fmt(f),
            Self::Invalid(message) => write!(f, "invalid Git input: {message}"),
            Self::Corrupt(message) => write!(f, "corrupt Git snapshot: {message}"),
            Self::Git(message) => write!(f, "Git operation failed: {message}"),
            Self::Io(error) => write!(f, "I/O error: {error}"),
        }
    }
}

impl std::error::Error for Error {}
impl From<storage::Error> for Error {
    fn from(error: storage::Error) -> Self {
        Self::Storage(error)
    }
}
impl From<io::Error> for Error {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Debug)]
pub struct GitRestoreResult {
    pub refs: usize,
    pub object_format: String,
    pub state: RestoreState,
}

pub fn backup_repository(repository: &Path, vault: &Path) -> Result<SnapshotCreation> {
    let repo = validate_repository_path(repository)?;
    let scratch = Scratch::new("git-backup")?;
    let git = GitContext::new(scratch.path())?;
    let (bundle, metadata) = prepare_bundle(&repo, scratch.path(), &git)?;
    let object_format_for_check = metadata.object_format.clone();
    let metadata_for_check = metadata.clone();
    let result = storage::create_git_snapshot(vault, &bundle, metadata, |staged_bundle| {
        verify_bundle(
            &git,
            staged_bundle,
            &object_format_for_check,
            Some(&metadata_for_check),
        )
        .map_err(|error| error.to_string())
    })?;
    Ok(result)
}

fn prepare_bundle(
    repo: &Path,
    scratch: &Path,
    git: &GitContext,
) -> Result<(PathBuf, GitSnapshotMetadata)> {
    let version = text_output(git.checked("git version", scratch, strings(&["--version"]))?)?;
    let is_bare = text_output(git.checked(
        "repository type",
        repo,
        strings(&["rev-parse", "--is-bare-repository"]),
    )?)?;
    if is_bare != "true" {
        let inside = text_output(git.checked(
            "repository validation",
            repo,
            strings(&["rev-parse", "--is-inside-work-tree"]),
        )?)?;
        if inside != "true" {
            return Err(Error::Invalid(
                "path is neither a bare repository nor a working tree".into(),
            ));
        }
    }
    reject_linked_worktree(git, repo)?;
    reject_partial_or_external_objects(git, repo)?;
    let shallow = text_output(git.checked(
        "shallow repository check",
        repo,
        strings(&["rev-parse", "--is-shallow-repository"]),
    )?)?;
    if shallow == "true" {
        return Err(Error::Invalid(
            "shallow repositories are not supported; unshallow them before backup".into(),
        ));
    }
    git.checked(
        "Git object integrity check",
        repo,
        strings(&["fsck", "--full", "--strict", "--no-reflogs"]),
    )?;

    let object_format = text_output(git.checked(
        "object format query",
        repo,
        strings(&["rev-parse", "--show-object-format"]),
    )?)?;
    if object_format != "sha1" && object_format != "sha256" {
        return Err(Error::Invalid(format!(
            "unsupported Git object format: {object_format}"
        )));
    }
    let refs = read_refs(git, repo)?;
    if refs.is_empty() {
        return Err(Error::Invalid(
            "empty repositories have no refs and cannot be represented by a Git bundle".into(),
        ));
    }
    let head_oid = text_output(git.checked(
        "HEAD resolution",
        repo,
        strings(&["rev-parse", "--verify", "HEAD^{commit}"]),
    )?)?;
    let head_ref_output = git.run(repo, strings(&["symbolic-ref", "--quiet", "HEAD"]))?;
    let symbolic_ref = if head_ref_output.status.success() {
        Some(text_output(head_ref_output.stdout)?)
    } else if head_ref_output.status.code() == Some(1) {
        None
    } else {
        return Err(command_failure("HEAD symbolic ref query", &head_ref_output));
    };
    if symbolic_ref.is_none() {
        let mut args = strings(&["for-each-ref", "--contains"]);
        args.push(head_oid.clone().into());
        args.extend(strings(&["--format=%(refname)"]));
        let containing_refs = git.checked("detached HEAD reachability check", repo, args)?;
        if containing_refs.is_empty() {
            return Err(Error::Invalid(
                "detached HEAD is not reachable from any ref; refusing a lossy bundle".into(),
            ));
        }
    }
    let metadata = GitSnapshotMetadata {
        bundle_path: "git/repository.bundle".into(),
        git_version: version,
        object_format: object_format.clone(),
        refs,
        head: GitHead {
            symbolic_ref,
            object_id: head_oid,
        },
    };

    let bundle = scratch.join("repository.bundle");
    let mut bundle_args = strings(&["bundle", "create"]);
    bundle_args.push(bundle.as_os_str().to_os_string());
    bundle_args.extend(strings(&["--all"]));
    git.checked("bundle creation", repo, bundle_args)?;
    Ok((bundle, metadata))
}

/// Capture the advertised GitHub mirror into an isolated caller-owned temporary directory.
/// The caller must provide a private, fresh directory and remove it after the operation.
pub fn capture_github_bundle(
    full_name: &str,
    scratch: &Path,
) -> Result<(PathBuf, GitSnapshotMetadata)> {
    if !git_vault_core_name_valid(full_name) {
        return Err(Error::Invalid("invalid GitHub repository identity".into()));
    }
    let scratch = validate_repository_path(scratch)?;
    let git = GitContext::new(&scratch)?;
    let mirror = scratch.join("mirror.git");
    let url = format!("https://github.com/{full_name}.git");
    let mut args = strings(&["clone", "--mirror", "--no-local", "--"]);
    args.push(url.into());
    args.push(git_argument_path(&mirror));
    let token = match env::var("GIT_VAULT_GITHUB_TOKEN") {
        Ok(value) if value.is_empty() => None,
        Ok(value) if value.bytes().all(|b| b.is_ascii_graphic()) => Some(value),
        Ok(_) | Err(env::VarError::NotUnicode(_)) => {
            return Err(Error::Invalid("invalid GitHub token".into()));
        }
        Err(env::VarError::NotPresent) => None,
    };
    let output = git.run_network(&scratch, args, token.as_deref())?;
    ensure_clone_success(&output)?;
    let (bundle, metadata) = prepare_bundle(&mirror, &scratch, &git)?;
    verify_bundle(&git, &bundle, &metadata.object_format, Some(&metadata))?;
    Ok((bundle, metadata))
}

fn git_vault_core_name_valid(name: &str) -> bool {
    git_vault_core::github::valid_repository_name(name)
}

pub fn verify_snapshot_bundle(vault: &Path, snapshot_id: &str) -> Result<bool> {
    let Some(bundle) = storage::verified_git_bundle(vault, snapshot_id)? else {
        return Ok(false);
    };
    verify_recorded_digest(&bundle.path, bundle.size, &bundle.sha256)?;
    let scratch = Scratch::new("git-verify")?;
    let git = GitContext::new(scratch.path())?;
    verify_bundle(
        &git,
        &bundle.path,
        &bundle.metadata.object_format,
        Some(&bundle.metadata),
    )?;
    verify_recorded_digest(&bundle.path, bundle.size, &bundle.sha256)?;
    Ok(true)
}

pub fn restore_repository(
    vault: &Path,
    snapshot_id: &str,
    destination: &Path,
    dry_run: bool,
) -> Result<GitRestoreResult> {
    let bundle = storage::verified_git_bundle(vault, snapshot_id)?
        .ok_or_else(|| Error::Invalid("selected snapshot is not a Git bundle snapshot".into()))?;
    verify_recorded_digest(&bundle.path, bundle.size, &bundle.sha256)?;
    let scratch = Scratch::new("git-restore")?;
    let git = GitContext::new(scratch.path())?;
    verify_bundle(
        &git,
        &bundle.path,
        &bundle.metadata.object_format,
        Some(&bundle.metadata),
    )?;
    let destination = storage::prepare_restore_destination_for_vault(vault, destination)?;
    if dry_run {
        return Ok(GitRestoreResult {
            refs: bundle.metadata.refs.len(),
            object_format: bundle.metadata.object_format,
            state: RestoreState::DryRunReady,
        });
    }

    let stage = storage::create_restore_staging(&destination)?;
    let mut clone_args = strings(&["-c", "protocol.file.allow=always", "clone", "--mirror"]);
    clone_args.push(git_argument_path(&bundle.path));
    clone_args.push(git_argument_path(&stage));
    git.checked("bundle clone", scratch.path(), clone_args)
        .map_err(|error| Error::Corrupt(error.to_string()))?;

    let config_remove = git.run(
        &stage,
        strings(&["config", "--remove-section", "remote.origin"]),
    )?;
    if !config_remove.status.success() {
        return Err(command_failure(
            "remove bundle-only remote configuration",
            &config_remove,
        ));
    }
    match &bundle.metadata.head.symbolic_ref {
        Some(reference) => {
            git.checked("restore symbolic HEAD", &stage, {
                let mut args = strings(&["symbolic-ref", "HEAD"]);
                args.push(reference.into());
                args
            })?;
        }
        None => {
            git.checked("restore detached HEAD", &stage, {
                let mut args = strings(&["update-ref", "--no-deref", "HEAD"]);
                args.push(bundle.metadata.head.object_id.clone().into());
                args
            })?;
        }
    }
    let restored_format = text_output(git.checked(
        "restored object format check",
        &stage,
        strings(&["rev-parse", "--show-object-format"]),
    )?)?;
    if restored_format != bundle.metadata.object_format {
        return Err(Error::Corrupt(
            "restored repository object format differs from the manifest".into(),
        ));
    }
    let restored_refs = read_refs(&git, &stage)?;
    if restored_refs != bundle.metadata.refs {
        return Err(Error::Corrupt(
            "restored refs or commit IDs differ from the manifest".into(),
        ));
    }
    let restored_head = text_output(git.checked(
        "restored HEAD check",
        &stage,
        strings(&["rev-parse", "--verify", "HEAD^{commit}"]),
    )?)?;
    if restored_head != bundle.metadata.head.object_id {
        return Err(Error::Corrupt(
            "restored HEAD commit ID differs from the manifest".into(),
        ));
    }
    git.checked(
        "restored Git object integrity check",
        &stage,
        strings(&["fsck", "--full", "--strict", "--no-reflogs"]),
    )
    .map_err(|error| Error::Corrupt(error.to_string()))?;
    verify_recorded_digest(&bundle.path, bundle.size, &bundle.sha256)?;
    let state = storage::publish_restore_staging(&stage, &destination)?;
    Ok(GitRestoreResult {
        refs: restored_refs.len(),
        object_format: restored_format,
        state,
    })
}

fn validate_repository_path(repository: &Path) -> Result<PathBuf> {
    let metadata = fs::symlink_metadata(repository)
        .map_err(|error| Error::Invalid(format!("repository path is unavailable: {error}")))?;
    if metadata.file_type().is_symlink() || !metadata.is_dir() {
        return Err(Error::Invalid(
            "repository path must be a real directory".into(),
        ));
    }
    Ok(repository.canonicalize()?)
}

fn reject_linked_worktree(git: &GitContext, repository: &Path) -> Result<()> {
    let git_dir = text_output(git.checked(
        "Git directory query",
        repository,
        strings(&["rev-parse", "--absolute-git-dir"]),
    )?)?;
    let common = text_output(git.checked(
        "Git common directory query",
        repository,
        strings(&["rev-parse", "--git-common-dir"]),
    )?)?;
    let git_dir = PathBuf::from(git_dir).canonicalize()?;
    let common = resolve_repo_relative(repository, Path::new(&common)).canonicalize()?;
    if git_dir != common {
        return Err(Error::Invalid(
            "linked worktrees are not supported as backup sources".into(),
        ));
    }
    Ok(())
}

fn reject_partial_or_external_objects(git: &GitContext, repository: &Path) -> Result<()> {
    let partial = git.run(
        repository,
        strings(&["config", "--local", "--get", "extensions.partialClone"]),
    )?;
    if partial.status.success() && !partial.stdout.is_empty() {
        return Err(Error::Invalid(
            "partial-clone repositories are not supported".into(),
        ));
    }
    if partial.status.code() != Some(1) && !partial.status.success() {
        return Err(command_failure(
            "partial-clone configuration check",
            &partial,
        ));
    }
    let promisor = git.run(
        repository,
        strings(&[
            "config",
            "--local",
            "--get-regexp",
            r"^remote\..*\.promisor$",
        ]),
    )?;
    if promisor.status.success() {
        let text = String::from_utf8_lossy(&promisor.stdout);
        if text
            .lines()
            .any(|line| line.split_whitespace().last() == Some("true"))
        {
            return Err(Error::Invalid(
                "repositories with promisor remotes are not supported".into(),
            ));
        }
    } else if promisor.status.code() != Some(1) {
        return Err(command_failure("promisor configuration check", &promisor));
    }
    for (label, argument) in [
        ("object alternates", "objects/info/alternates"),
        ("legacy grafts", "info/grafts"),
    ] {
        let value = text_output(git.checked("Git storage path query", repository, {
            let mut args = strings(&["rev-parse", "--git-path"]);
            args.push(argument.into());
            args
        })?)?;
        let path = resolve_repo_relative(repository, Path::new(&value));
        if path.exists() {
            return Err(Error::Invalid(format!(
                "repository uses unsupported {label}"
            )));
        }
    }
    Ok(())
}

fn resolve_repo_relative(repository: &Path, path: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        repository.join(path)
    }
}

fn read_refs(git: &GitContext, repository: &Path) -> Result<Vec<GitRef>> {
    let output = git.checked(
        "ref enumeration",
        repository,
        strings(&[
            "for-each-ref",
            "--format=%(refname)%09%(objectname)%09%(*objectname)",
        ]),
    )?;
    let text = String::from_utf8(output)
        .map_err(|_| Error::Invalid("repository contains non-UTF-8 ref names".into()))?;
    let mut refs = Vec::new();
    for line in text.lines() {
        let mut fields = line.split('\t');
        let name = fields.next().unwrap_or_default();
        let object_id = fields.next().unwrap_or_default();
        let peeled = fields.next().unwrap_or_default();
        if name.is_empty() || object_id.is_empty() || fields.next().is_some() {
            return Err(Error::Git("Git returned malformed ref metadata".into()));
        }
        refs.push(GitRef {
            name: name.into(),
            object_id: object_id.into(),
            peeled_object_id: if peeled.is_empty() {
                None
            } else {
                Some(peeled.into())
            },
        });
    }
    refs.sort_by(|left, right| left.name.cmp(&right.name));
    Ok(refs)
}

fn verify_bundle(
    git: &GitContext,
    bundle: &Path,
    object_format: &str,
    expected: Option<&GitSnapshotMetadata>,
) -> Result<()> {
    let metadata = fs::symlink_metadata(bundle)?;
    if metadata.file_type().is_symlink() || !metadata.is_file() {
        return Err(Error::Invalid("bundle path is not a regular file".into()));
    }
    let verify_repo = git
        .scratch
        .path()
        .join(format!("verify-{}", Uuid::new_v4()));
    let mut init = strings(&["init", "--quiet", "--bare"]);
    init.push(format!("--object-format={object_format}").into());
    init.push(verify_repo.as_os_str().to_os_string());
    git.checked(
        "temporary bundle verifier initialization",
        git.scratch.path(),
        init,
    )?;
    git.checked(
        "bundle prerequisite and format verification",
        &verify_repo,
        {
            let mut args = strings(&["bundle", "verify"]);
            args.push(git_argument_path(bundle));
            args
        },
    )
    .map_err(|error| Error::Corrupt(error.to_string()))?;
    let imported = git
        .scratch
        .path()
        .join(format!("import-{}", Uuid::new_v4()));
    git.checked("bundle object import", git.scratch.path(), {
        let mut args = strings(&[
            "-c",
            "protocol.file.allow=always",
            "clone",
            "--mirror",
            "--",
        ]);
        args.push(git_argument_path(bundle));
        args.push(git_argument_path(&imported));
        args
    })
    .map_err(|error| Error::Corrupt(error.to_string()))?;
    git.checked(
        "bundle object connectivity",
        &imported,
        strings(&["fsck", "--full", "--strict", "--no-reflogs"]),
    )
    .map_err(|error| Error::Corrupt(error.to_string()))?;
    if let Some(expected) = expected {
        if read_refs(git, &imported)? != expected.refs {
            return Err(Error::Corrupt(
                "bundle refs or peeled IDs differ from manifest".into(),
            ));
        }
        let oid = text_output(git.checked("bundle HEAD object", &imported, {
            let mut args = strings(&["rev-parse", "--verify"]);
            args.push(format!("{}^{{commit}}", expected.head.object_id).into());
            args
        })?)?;
        if oid != expected.head.object_id
            || expected.head.symbolic_ref.as_ref().is_some_and(|name| {
                !expected
                    .refs
                    .iter()
                    .any(|r| &r.name == name && r.object_id == oid)
            })
        {
            return Err(Error::Corrupt("bundle HEAD differs from manifest".into()));
        }
    }
    let heads = git
        .checked("bundle ref enumeration", &verify_repo, {
            let mut args = strings(&["bundle", "list-heads"]);
            args.push(git_argument_path(bundle));
            args
        })
        .map_err(|error| Error::Corrupt(error.to_string()))?;
    if let Some(expected) = expected {
        compare_advertised_refs(&heads, &expected.refs)?;
    }
    Ok(())
}

fn git_argument_path(path: &Path) -> std::ffi::OsString {
    #[cfg(windows)]
    {
        const VERBATIM_PREFIX: &str = r"\\?\";
        let path_text = path.as_os_str().to_string_lossy();
        if let Some(path_text) = path_text.strip_prefix(VERBATIM_PREFIX) {
            let path_text = path_text
                .strip_prefix(r"UNC\")
                .map(|unc_path| format!(r"\\{unc_path}"))
                .unwrap_or_else(|| path_text.to_owned());
            return path_text.into();
        }
    }
    path.as_os_str().to_os_string()
}

fn compare_advertised_refs(output: &[u8], refs: &[GitRef]) -> Result<()> {
    let text = String::from_utf8(output.to_vec())
        .map_err(|_| Error::Git("bundle contains non-UTF-8 ref names".into()))?;
    let mut actual = BTreeMap::new();
    for line in text.lines() {
        let Some((oid, name)) = line.split_once(' ') else {
            return Err(Error::Git(
                "bundle returned malformed advertised refs".into(),
            ));
        };
        if name != "HEAD" {
            actual.insert(name.to_owned(), oid.to_owned());
        }
    }
    let expected = refs
        .iter()
        .map(|reference| (reference.name.clone(), reference.object_id.clone()))
        .collect::<BTreeMap<_, _>>();
    if actual != expected {
        return Err(Error::Corrupt(
            "bundle refs differ from the captured ref list".into(),
        ));
    }
    Ok(())
}

fn verify_recorded_digest(path: &Path, expected_size: u64, expected_hash: &str) -> Result<()> {
    let (size, hash) = hash_file(path)?;
    if size != expected_size || !hash.eq_ignore_ascii_case(expected_hash) {
        return Err(Error::Corrupt(
            "bundle changed or failed SHA-256 verification".into(),
        ));
    }
    Ok(())
}

fn hash_file(path: &Path) -> Result<(u64, String)> {
    use sha2::{Digest, Sha256};
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut size = 0u64;
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let amount = file.read(&mut buffer)?;
        if amount == 0 {
            break;
        }
        size = size
            .checked_add(amount as u64)
            .ok_or_else(|| Error::Invalid("bundle size overflow".into()))?;
        hasher.update(&buffer[..amount]);
    }
    Ok((size, format!("{:x}", hasher.finalize())))
}

struct Scratch {
    path: PathBuf,
}
impl Scratch {
    fn new(label: &str) -> Result<Self> {
        for _ in 0..10 {
            let path = env::temp_dir().join(format!("git-vault-{label}-{}", Uuid::new_v4()));
            match fs::create_dir(&path) {
                Ok(()) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        fs::set_permissions(&path, fs::Permissions::from_mode(0o700))?;
                    }
                    return Ok(Self { path });
                }
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(error) => return Err(Error::Io(error)),
            }
        }
        Err(Error::Io(io::Error::other(
            "could not allocate a unique Git scratch directory",
        )))
    }
    fn path(&self) -> &Path {
        &self.path
    }
}
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct GitContext {
    scratch: Scratch,
    global_config: PathBuf,
    template_dir: PathBuf,
    binary: OsString,
}
impl GitContext {
    fn new(root: &Path) -> Result<Self> {
        Self::with_binary(root, OsString::from("git"))
    }

    fn with_binary(_root: &Path, binary: OsString) -> Result<Self> {
        let scratch = Scratch::new("git-config")?;
        let global_config = scratch.path().join("empty.gitconfig");
        let template_dir = scratch.path().join("empty-template");
        OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&global_config)?;
        fs::create_dir(&template_dir)?;
        Ok(Self {
            scratch,
            global_config,
            template_dir,
            binary,
        })
    }

    fn run_network(
        &self,
        cwd: &Path,
        args: Vec<OsString>,
        token: Option<&str>,
    ) -> Result<CommandOutput> {
        use base64::Engine;
        let mut command = Command::new(&self.binary);
        command
            .env_clear()
            .env("PATH", env::var_os("PATH").unwrap_or_default())
            .env("HOME", self.scratch.path())
            .env("GIT_CONFIG_GLOBAL", &self.global_config)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TEMPLATE_DIR", &self.template_dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "")
            .env("GIT_ALLOW_PROTOCOL", "https")
            .env("GIT_PROTOCOL_FROM_USER", "0")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_CONFIG_COUNT", if token.is_some() { "3" } else { "2" })
            .env("GIT_CONFIG_KEY_0", "credential.helper")
            .env("GIT_CONFIG_VALUE_0", "")
            .env("GIT_CONFIG_KEY_1", "http.followRedirects")
            .env("GIT_CONFIG_VALUE_1", "false")
            .current_dir(cwd)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(token) = token {
            let encoded =
                base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"));
            command
                .env("GIT_CONFIG_KEY_2", "http.https://github.com/.extraHeader")
                .env(
                    "GIT_CONFIG_VALUE_2",
                    format!("Authorization: Basic {encoded}"),
                );
        }
        #[cfg(windows)]
        if let Some(root) = env::var_os("SYSTEMROOT") {
            command.env("SYSTEMROOT", root);
        }
        let child = process::spawn(&mut command)
            .map_err(|_| Error::Git("could not start GitHub mirror clone".into()))?;
        collect_process_output(child)
    }

    fn run(&self, cwd: &Path, args: Vec<OsString>) -> Result<CommandOutput> {
        let path = env::var_os("PATH").unwrap_or_default();
        #[cfg(windows)]
        let cwd = PathBuf::from(git_argument_path(cwd));
        #[cfg(not(windows))]
        let cwd = cwd.to_path_buf();
        let mut command = Command::new(&self.binary);
        command
            .env_clear()
            .env("PATH", path)
            .env("HOME", self.scratch.path())
            .env("GIT_CONFIG_GLOBAL", &self.global_config)
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TEMPLATE_DIR", &self.template_dir)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_NO_LAZY_FETCH", "1")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .env("GIT_PROTOCOL_FROM_USER", "0")
            .env("TMPDIR", self.scratch.path())
            .env("TEMP", self.scratch.path())
            .env("TMP", self.scratch.path())
            .current_dir(&cwd)
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        if let Some(system_root) = env::var_os("SYSTEMROOT") {
            command.env("SYSTEMROOT", system_root);
        }
        let child = process::spawn(&mut command).map_err(|error| {
            if error.kind() == io::ErrorKind::NotFound {
                Error::Invalid("system Git was not found on PATH".into())
            } else {
                Error::Io(io::Error::new(
                    error.kind(),
                    format!("could not start Git in {}: {error}", cwd.display()),
                ))
            }
        })?;
        collect_process_output(child)
    }

    fn checked(&self, label: &str, cwd: &Path, args: Vec<OsString>) -> Result<Vec<u8>> {
        let output = self.run(cwd, args)?;
        if !output.status.success() || output.truncated {
            return Err(command_failure(label, &output));
        }
        Ok(output.stdout)
    }
}

fn ensure_clone_success(output: &CommandOutput) -> Result<()> {
    // Git diagnostics can contain server-controlled text and credentials.
    if !output.status.success() || output.truncated {
        return Err(Error::Git("GitHub mirror clone failed".into()));
    }
    Ok(())
}

#[derive(Debug)]
struct CommandOutput {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    truncated: bool,
}

fn collect_process_output(child: process::ManagedChild) -> Result<CommandOutput> {
    collect_process_output_with_timeout(child, COMMAND_TIMEOUT)
}

fn collect_process_output_with_timeout(
    mut child: process::ManagedChild,
    timeout: Duration,
) -> Result<CommandOutput> {
    let stdout = child
        .child
        .stdout
        .take()
        .ok_or_else(|| Error::Git("Git stdout pipe was unavailable".into()))?;
    let stderr = child
        .child
        .stderr
        .take()
        .ok_or_else(|| Error::Git("Git stderr pipe was unavailable".into()))?;
    let mut stdout = process::PipeReader::new(stdout)?;
    let mut stderr = process::PipeReader::new(stderr)?;
    let started = Instant::now();
    let timeout_error =
        || Error::Git("Git command or output collection exceeded its timeout".into());
    let mut exited = false;
    loop {
        // Each read is nonblocking and bounded, including for inherited pipes.
        let progress = stdout.poll()? | stderr.poll()?;
        if !exited && child.exited()? {
            child.terminate_group()?;
            exited = true;
        }
        if exited && stdout.done() && stderr.done() {
            break;
        }
        if started.elapsed() >= timeout {
            return Err(timeout_error());
        }
        if !progress {
            thread::sleep(Duration::from_millis(10).min(timeout.saturating_sub(started.elapsed())));
        }
    }
    let status = child.reap(Duration::from_secs(2))?;
    let (stdout, stdout_truncated) = stdout.finish();
    let (stderr, stderr_truncated) = stderr.finish();
    Ok(CommandOutput {
        status,
        stdout,
        stderr,
        truncated: stdout_truncated || stderr_truncated,
    })
}

fn command_failure(label: &str, output: &CommandOutput) -> Error {
    let mut detail = String::from_utf8_lossy(&output.stderr).trim().to_owned();
    if detail.len() > MAX_ERROR_BYTES {
        let boundary = detail
            .char_indices()
            .map(|(index, _)| index)
            .take_while(|index| *index <= MAX_ERROR_BYTES)
            .last()
            .unwrap_or(0);
        detail.truncate(boundary);
        detail.push('…');
    }
    if output.truncated {
        detail.push_str(" (output was truncated)");
    }
    if detail.is_empty() {
        detail = format!("exit status {}", output.status);
    }
    Error::Git(format!("{label}: {detail}"))
}

fn strings(values: &[&str]) -> Vec<OsString> {
    values.iter().map(OsString::from).collect()
}

fn text_output(output: Vec<u8>) -> Result<String> {
    String::from_utf8(output)
        .map(|value| value.trim().to_owned())
        .map_err(|_| Error::Git("Git returned non-UTF-8 output".into()))
}

/// Restore a unified snapshot into a new directory without contacting GitHub.
pub fn restore_remote_repository(
    vault: &Path,
    snapshot_id: &str,
    destination: &Path,
    dry_run: bool,
) -> Result<GitRestoreResult> {
    let remote = storage::verified_remote_snapshot(vault, snapshot_id)?
        .ok_or_else(|| Error::Invalid("not a unified GitHub snapshot".into()))?;
    let checked = restore_repository(vault, snapshot_id, destination, true)?;
    let destination = storage::prepare_restore_destination_for_vault(vault, destination)?;
    if dry_run {
        return Ok(checked);
    }
    let stage = storage::create_restore_staging(&destination)?;
    let restored = restore_repository(vault, snapshot_id, &stage.join("repository.git"), false)?;
    // The inner mirror is already published within our private stage. Preserve
    // uncertainty through the outer publication, especially on Windows.
    let mirror_uncertain = restored.state == RestoreState::PublishedWithUncertainDurability;
    storage::restore_remote_payloads(vault, snapshot_id, &stage)?;
    let published = storage::publish_restore_staging(&stage, &destination)?;
    let state = if mirror_uncertain {
        RestoreState::PublishedWithUncertainDurability
    } else {
        published
    };
    Ok(GitRestoreResult {
        refs: remote.bundle.metadata.refs.len(),
        object_format: remote.bundle.metadata.object_format,
        state,
    })
}

/// Check a staged bundle against its recorded refs and complete object database.
pub fn verify_staged_bundle(path: &Path, metadata: &GitSnapshotMetadata) -> Result<()> {
    let scratch = Scratch::new("git-verify")?;
    let git = GitContext::new(scratch.path())?;
    verify_bundle(&git, path, &metadata.object_format, Some(metadata))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn credential_failure_helper() {
        use base64::Engine;
        let expected = format!(
            "Authorization: Basic {}",
            base64::engine::general_purpose::STANDARD.encode("x-access-token:synthetic-token")
        );
        if env::var("GIT_CONFIG_VALUE_2").as_deref() == Ok(expected.as_str()) {
            panic!("synthetic Git diagnostic: {expected}");
        }
    }

    #[test]
    fn network_failure_suppresses_git_diagnostics() {
        let temp = tempfile::tempdir().unwrap();
        let git =
            GitContext::with_binary(temp.path(), env::current_exe().unwrap().into_os_string())
                .unwrap();
        let output = git
            .run_network(
                temp.path(),
                strings(&["--exact", "tests::credential_failure_helper"]),
                Some("synthetic-token"),
            )
            .unwrap();
        assert!(!output.status.success());
        let error = ensure_clone_success(&output).unwrap_err().to_string();
        assert!(!error.contains("synthetic-token"));
        assert!(!error.contains("Basic"));
    }

    #[test]
    fn process_helper() {
        let Ok(mode) = env::var("GIT_VAULT_TEST_PROCESS_MODE") else {
            return;
        };
        let marker = PathBuf::from(env::var_os("GIT_VAULT_TEST_MARKER").unwrap());
        match mode.as_str() {
            "parent-exit" | "parent-wait" => {
                // The parent-exit case deliberately leaves a descendant holding the pipes.
                #[allow(clippy::zombie_processes)]
                let mut descendant = Command::new(env::current_exe().unwrap())
                    .args(["--exact", "tests::process_helper", "--nocapture"])
                    .env("GIT_VAULT_TEST_PROCESS_MODE", "descendant")
                    .stdout(Stdio::inherit())
                    .stderr(Stdio::inherit())
                    .spawn()
                    .unwrap();
                let start = Instant::now();
                while !marker.exists() && start.elapsed() < Duration::from_secs(5) {
                    thread::sleep(Duration::from_millis(10));
                }
                if mode == "parent-wait" {
                    let _ = descendant.wait();
                }
            }
            "descendant" => {
                fs::write(&marker, b"ready").unwrap();
                thread::sleep(Duration::from_secs(2));
                fs::write(marker.with_extension("escaped"), b"still running").unwrap();
            }
            _ => panic!("unknown helper mode"),
        }
    }

    fn helper_command(mode: &str, marker: &Path) -> Command {
        let mut command = Command::new(env::current_exe().unwrap());
        command
            .args(["--exact", "tests::process_helper", "--nocapture"])
            .env("GIT_VAULT_TEST_PROCESS_MODE", mode)
            .env("GIT_VAULT_TEST_MARKER", marker)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        command
    }

    #[test]
    fn process_groups_stop_descendants_on_exit_and_timeout() {
        let temp = tempfile::tempdir().unwrap();
        for (index, mode) in ["parent-exit", "parent-wait", "parent-wait"]
            .iter()
            .enumerate()
        {
            let marker = temp.path().join(format!("marker-{index}"));
            let mut command = helper_command(mode, &marker);
            command.env("GIT_CONFIG_VALUE_2", "synthetic-timeout-token");
            let child = process::spawn(&mut command).unwrap();
            let start = Instant::now();
            let result = collect_process_output_with_timeout(child, Duration::from_secs(1));
            assert!(marker.exists(), "descendant did not start");
            if *mode == "parent-exit" {
                assert!(result.unwrap().status.success());
            } else {
                let error = result.unwrap_err().to_string();
                assert!(error.contains("timeout"));
                assert!(!error.contains("synthetic-timeout-token"));
            }
            assert!(start.elapsed() < Duration::from_secs(4));
        }
        thread::sleep(Duration::from_secs(2));
        for index in 0..3 {
            assert!(!temp.path().join(format!("marker-{index}.escaped")).exists());
        }
    }

    #[test]
    fn managed_process_completes_normally() {
        let temp = tempfile::tempdir().unwrap();
        let mut command = helper_command("unused", &temp.path().join("marker"));
        command.env_remove("GIT_VAULT_TEST_PROCESS_MODE");
        let output = collect_process_output(process::spawn(&mut command).unwrap()).unwrap();
        assert!(output.status.success());
        assert!(!output.stdout.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn git_paths_remove_windows_verbatim_prefixes() {
        assert_eq!(
            git_argument_path(Path::new(r"\\?\C:\temp\mirror")),
            OsString::from(r"C:\temp\mirror")
        );
        assert_eq!(
            git_argument_path(Path::new(r"\\?\UNC\server\share\mirror")),
            OsString::from(r"\\server\share\mirror")
        );
    }

    fn run(ctx: &GitContext, cwd: &Path, label: &str, values: &[&str]) -> Vec<u8> {
        ctx.checked(label, cwd, strings(values)).unwrap()
    }

    fn init_worktree(ctx: &GitContext, path: &Path) {
        fs::create_dir_all(path).unwrap();
        run(
            ctx,
            path,
            "test repository init",
            &["init", "--quiet", "--initial-branch=main"],
        );
        fs::write(path.join("first.txt"), "first commit\n").unwrap();
        run(ctx, path, "test add", &["add", "-A"]);
        ctx.checked(
            "test commit",
            path,
            strings(&[
                "-c",
                "user.name=Git Vault Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--quiet",
                "-m",
                "first",
            ]),
        )
        .unwrap();
        run(ctx, path, "test branch", &["branch", "feature/β"]);
        run(
            ctx,
            path,
            "test lightweight tag",
            &["tag", "v1-lightweight"],
        );
        ctx.checked(
            "test annotated tag",
            path,
            strings(&[
                "-c",
                "user.name=Git Vault Test",
                "-c",
                "user.email=test@example.invalid",
                "tag",
                "-a",
                "v1.0",
                "-m",
                "release",
            ]),
        )
        .unwrap();
        run(
            ctx,
            path,
            "test checkout",
            &["checkout", "--quiet", "feature/β"],
        );
        fs::write(path.join("second.txt"), "second commit\n").unwrap();
        run(ctx, path, "test add second", &["add", "-A"]);
        ctx.checked(
            "test second commit",
            path,
            strings(&[
                "-c",
                "user.name=Git Vault Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--quiet",
                "-m",
                "second",
            ]),
        )
        .unwrap();
    }

    fn ref_map(ctx: &GitContext, repo: &Path) -> Vec<GitRef> {
        read_refs(ctx, repo).unwrap()
    }

    #[test]
    fn backups_and_restores_branches_tags_and_unicode_paths_offline() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("source repo Ω");
        let vault = temp.path().join("backup vault");
        let destination = temp.path().join("restored repo Ω");
        let ctx = GitContext::new(temp.path()).unwrap();
        init_worktree(&ctx, &repo);
        storage::init_vault(&vault).unwrap();
        let refs_before = ref_map(&ctx, &repo);
        let status_before = run(&ctx, &repo, "source status", &["status", "--porcelain"]);

        let snapshot = backup_repository(&repo, &vault).unwrap();
        assert_eq!(
            snapshot.state,
            if cfg!(windows) {
                storage::PublicationState::PublishedWithUncertainDurability
            } else {
                storage::PublicationState::Published
            }
        );
        assert!(
            storage::verify(&vault, Some(&snapshot.id)).unwrap()[0]
                .1
                .is_clean()
        );
        assert!(verify_snapshot_bundle(&vault, &snapshot.id).unwrap());
        assert_eq!(ref_map(&ctx, &repo), refs_before);
        assert_eq!(
            run(&ctx, &repo, "source status", &["status", "--porcelain"]),
            status_before
        );

        let restored = restore_repository(&vault, &snapshot.id, &destination, false).unwrap();
        assert_eq!(
            restored.state,
            if cfg!(windows) {
                RestoreState::PublishedWithUncertainDurability
            } else {
                RestoreState::Published
            }
        );
        assert_eq!(ref_map(&ctx, &destination), refs_before);
        assert_eq!(
            text_output(
                ctx.checked(
                    "restored HEAD",
                    &destination,
                    strings(&["symbolic-ref", "HEAD"])
                )
                .unwrap()
            )
            .unwrap(),
            "refs/heads/feature/β"
        );
        assert_eq!(
            text_output(
                ctx.checked(
                    "restored HEAD oid",
                    &destination,
                    strings(&["rev-parse", "HEAD"])
                )
                .unwrap()
            )
            .unwrap(),
            text_output(
                ctx.checked("source HEAD oid", &repo, strings(&["rev-parse", "HEAD"]))
                    .unwrap()
            )
            .unwrap()
        );
        run(
            &ctx,
            &destination,
            "restored fsck",
            &["fsck", "--full", "--strict", "--no-reflogs"],
        );
    }

    #[test]
    fn bare_repositories_round_trip_as_mirrors() {
        let temp = tempfile::tempdir().unwrap();
        let work = temp.path().join("work");
        let bare = temp.path().join("bare repo");
        let vault = temp.path().join("vault");
        let destination = temp.path().join("restored bare");
        let ctx = GitContext::new(temp.path()).unwrap();
        init_worktree(&ctx, &work);
        ctx.checked("test bare clone", temp.path(), {
            let mut args = strings(&[
                "-c",
                "protocol.file.allow=always",
                "clone",
                "--quiet",
                "--bare",
            ]);
            args.push(work.as_os_str().to_os_string());
            args.push(bare.as_os_str().to_os_string());
            args
        })
        .unwrap();
        storage::init_vault(&vault).unwrap();
        let expected = ref_map(&ctx, &bare);
        let result = backup_repository(&bare, &vault).unwrap();
        restore_repository(&vault, &result.id, &destination, false).unwrap();
        assert_eq!(ref_map(&ctx, &destination), expected);
        assert_eq!(
            text_output(
                ctx.checked(
                    "bare status",
                    &destination,
                    strings(&["rev-parse", "--is-bare-repository"])
                )
                .unwrap()
            )
            .unwrap(),
            "true"
        );
    }

    #[test]
    fn empty_repositories_and_linked_worktrees_are_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let empty = temp.path().join("empty");
        let vault = temp.path().join("vault");
        let ctx = GitContext::new(temp.path()).unwrap();
        fs::create_dir(&empty).unwrap();
        run(
            &ctx,
            &empty,
            "empty repo init",
            &["init", "--quiet", "--bare"],
        );
        storage::init_vault(&vault).unwrap();
        assert!(matches!(
            backup_repository(&empty, &vault),
            Err(Error::Invalid(_))
        ));

        let work = temp.path().join("work");
        init_worktree(&ctx, &work);
        let linked = temp.path().join("linked worktree");
        ctx.checked("test linked worktree", &work, {
            let mut args = strings(&["worktree", "add", "--detach"]);
            args.push(linked.as_os_str().to_os_string());
            args
        })
        .unwrap();
        assert!(matches!(
            backup_repository(&linked, &vault),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn corrupted_bundle_is_rejected_and_destination_is_not_created() {
        let temp = tempfile::tempdir().unwrap();
        let repo = temp.path().join("repo");
        let vault = temp.path().join("vault");
        let destination = temp.path().join("destination");
        let ctx = GitContext::new(temp.path()).unwrap();
        init_worktree(&ctx, &repo);
        storage::init_vault(&vault).unwrap();
        let result = backup_repository(&repo, &vault).unwrap();
        let bundle_path = vault
            .join("snapshots")
            .join(&result.id)
            .join("data/git/repository.bundle");
        let mut bytes = fs::read(&bundle_path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0x80;
        fs::write(bundle_path, bytes).unwrap();
        assert!(verify_snapshot_bundle(&vault, &result.id).is_err());
        assert!(restore_repository(&vault, &result.id, &destination, false).is_err());
        assert!(!destination.exists());
    }

    #[test]
    fn detached_head_is_restored_and_unreferenced_detached_commits_are_rejected() {
        let temp = tempfile::tempdir().unwrap();
        let repository = temp.path().join("repo");
        let vault = temp.path().join("vault");
        let destination = temp.path().join("detached-restore");
        let ctx = GitContext::new(temp.path()).unwrap();
        init_worktree(&ctx, &repository);
        run(
            &ctx,
            &repository,
            "detach test HEAD",
            &["checkout", "--quiet", "--detach"],
        );
        storage::init_vault(&vault).unwrap();
        let snapshot = backup_repository(&repository, &vault).unwrap();
        restore_repository(&vault, &snapshot.id, &destination, false).unwrap();
        let symbolic = ctx
            .run(&destination, strings(&["symbolic-ref", "--quiet", "HEAD"]))
            .unwrap();
        assert_eq!(symbolic.status.code(), Some(1));
        assert_eq!(
            text_output(
                ctx.checked(
                    "detached HEAD",
                    &destination,
                    strings(&["rev-parse", "HEAD"])
                )
                .unwrap()
            )
            .unwrap(),
            text_output(
                ctx.checked(
                    "source detached HEAD",
                    &repository,
                    strings(&["rev-parse", "HEAD"])
                )
                .unwrap()
            )
            .unwrap()
        );

        let orphan = temp.path().join("orphan");
        init_worktree(&ctx, &orphan);
        run(
            &ctx,
            &orphan,
            "create orphan commit branch",
            &["checkout", "--quiet", "-b", "temporary-orphan"],
        );
        fs::write(
            orphan.join("orphan.txt"),
            "not referenced by a retained ref\n",
        )
        .unwrap();
        run(&ctx, &orphan, "stage orphan commit", &["add", "-A"]);
        ctx.checked(
            "create orphan commit",
            &orphan,
            strings(&[
                "-c",
                "user.name=Git Vault Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--quiet",
                "-m",
                "orphan",
            ]),
        )
        .unwrap();
        run(
            &ctx,
            &orphan,
            "detach orphan commit",
            &["checkout", "--quiet", "--detach"],
        );
        run(
            &ctx,
            &orphan,
            "delete orphan ref",
            &["branch", "-D", "temporary-orphan"],
        );
        assert!(matches!(
            backup_repository(&orphan, &vault),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn sha256_object_format_round_trips_when_supported_by_system_git() {
        let temp = tempfile::tempdir().unwrap();
        let repository = temp.path().join("sha256 repo");
        let vault = temp.path().join("vault");
        let destination = temp.path().join("sha256 restored");
        fs::create_dir(&repository).unwrap();
        let ctx = GitContext::new(temp.path()).unwrap();
        let init = ctx
            .run(
                &repository,
                strings(&[
                    "init",
                    "--quiet",
                    "--object-format=sha256",
                    "--initial-branch=main",
                ]),
            )
            .unwrap();
        if !init.status.success() {
            eprintln!("skipping SHA-256 object-format case: installed Git does not support it");
            return;
        }
        fs::write(repository.join("file"), "sha256 object format\n").unwrap();
        run(&ctx, &repository, "stage SHA-256 repo", &["add", "-A"]);
        ctx.checked(
            "commit SHA-256 repo",
            &repository,
            strings(&[
                "-c",
                "user.name=Git Vault Test",
                "-c",
                "user.email=test@example.invalid",
                "commit",
                "--quiet",
                "-m",
                "sha256",
            ]),
        )
        .unwrap();
        storage::init_vault(&vault).unwrap();
        let snapshot = backup_repository(&repository, &vault).unwrap();
        let restored = restore_repository(&vault, &snapshot.id, &destination, false).unwrap();
        assert_eq!(restored.object_format, "sha256");
        assert_eq!(ref_map(&ctx, &repository), ref_map(&ctx, &destination));
    }

    #[test]
    fn restore_rejects_destination_inside_vault() {
        let temp = tempfile::tempdir().unwrap();
        let repository = temp.path().join("repo");
        let vault = temp.path().join("vault");
        let ctx = GitContext::new(temp.path()).unwrap();
        init_worktree(&ctx, &repository);
        storage::init_vault(&vault).unwrap();
        let snapshot = backup_repository(&repository, &vault).unwrap();
        assert!(matches!(
            restore_repository(&vault, &snapshot.id, &vault.join("inside"), true),
            Err(Error::Storage(storage::Error::Invalid(_)))
        ));
        assert!(!vault.join("inside").exists());
    }

    #[test]
    fn reports_missing_git_without_a_shell() {
        let temp = tempfile::tempdir().unwrap();
        let ctx =
            GitContext::with_binary(temp.path(), OsString::from("git-vault-no-such-git")).unwrap();
        let error = ctx.run(temp.path(), strings(&["--version"])).unwrap_err();
        assert!(matches!(error, Error::Invalid(_)));
    }
}
