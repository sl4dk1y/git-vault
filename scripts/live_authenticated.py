#!/usr/bin/env python3
"""Local Git Vault LIVE TEST 002. Never prints subprocess output or credentials."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import tempfile
import time
import urllib.request
import uuid

REPO = "sl4dk1y/git-vault"
REPO_ID = 1496845874
TOKEN = "GIT_VAULT_GITHUB_TOKEN"
ROOT = Path(__file__).resolve().parents[1]


def digest(data):
    return hashlib.sha256(data).hexdigest()


def clean_env():
    env = os.environ.copy()
    for key in (TOKEN, "GH_TOKEN", "GITHUB_TOKEN", "RUST_LOG", "RUST_BACKTRACE"):
        env.pop(key, None)
    return env


def run(binary, args, env):
    return subprocess.run([str(binary), *map(str, args)], env=env,
                          capture_output=True, timeout=180, check=False)


def checked(result, secret):
    if secret and (secret in result.stdout or secret in result.stderr):
        raise RuntimeError("credential leakage detected")
    if result.returncode:
        raise RuntimeError("CLI command failed")
    return result.stdout


def audit_tree(root, secret):
    for path in root.rglob("*"):
        if path.is_file() and not path.is_symlink() and secret in path.read_bytes():
            raise RuntimeError("credential leakage detected")


def snapshot(vault, output):
    match = re.fullmatch(rb"Created complete GitHub metadata snapshot ([0-9a-f-]{36})\s*", output)
    if not match:
        raise RuntimeError("unexpected snapshot result")
    sid = str(uuid.UUID(match[1].decode()))
    path = vault / "snapshots" / sid
    return sid, path, json.loads((path / "manifest.json").read_bytes())


def inspect(path, manifest):
    gh = manifest["github"]
    assert manifest["schema_version"] == 4 and manifest["source"]["kind"] == "github-metadata"
    assert gh["repository_id"] == REPO_ID and gh["completeness"] == "complete"
    for item in manifest["files"]:
        data = (path / "data" / item["path"]).read_bytes()
        assert len(data) == item["size"] and digest(data) == item["sha256"]
    counts = {}
    for page in gh["inventory"]:
        data = (path / "data" / page["path"]).read_bytes()
        assert digest(data) == page["sha256"]
        json.loads(data)
        counts[page["resource"]] = counts.get(page["resource"], 0) + page["record_count"]
    records = json.loads((path / "data/github/records.json").read_bytes())
    normalized = {}
    for record in records["records"]:
        key = record["resource"]
        normalized[key] = normalized.get(key, 0) + 1
    return {"raw_pages": len(gh["inventory"]), "raw_counts": counts,
            "normalized_counts": normalized, "payload_bytes": sum(f["size"] for f in manifest["files"])}


class NoRedirect(urllib.request.HTTPRedirectHandler):
    def redirect_request(self, *args, **kwargs):
        raise RuntimeError("redirect refused")


def control(endpoint, token):
    # Endpoints come only from the fixed target inventory, with an explicit allowlist.
    prefix = "/repos/" + REPO
    if not (endpoint == prefix or endpoint.startswith(prefix + "/")) or "://" in endpoint or ".." in endpoint:
        raise RuntimeError("unexpected endpoint")
    headers = {"Accept": "application/vnd.github+json", "User-Agent": "git-vault-live-validation",
               "X-GitHub-Api-Version": "2026-03-10"}
    if token:
        headers["Authorization"] = "Bearer " + token
    opener = urllib.request.build_opener(urllib.request.ProxyHandler({}), NoRedirect())
    with opener.open(urllib.request.Request("https://api.github.com" + endpoint, headers=headers), timeout=30) as response:
        return json.load(response)


def compare_controls(path, manifest, token):
    results = {}
    fields = ("id", "number", "name", "state", "title", "default_branch", "full_name", "color", "tag_name")
    for page in manifest["github"]["inventory"]:
        raw = json.loads((path / "data" / page["path"]).read_bytes())
        live = control(page["endpoint"], token)
        a = raw if isinstance(raw, list) else [raw]
        b = live if isinstance(live, list) else [live]
        left = {x["id"]: x for x in a}
        right = {x["id"]: x for x in b}
        same = left.keys() == right.keys() and all(
            all(left[i].get(k) == right[i].get(k) for k in fields) for i in left)
        resource = page["resource"]
        results.setdefault(resource, []).append(same)
    return {key: all(values) for key, values in results.items()}


def semantic_copy(vault, dest, sid):
    shutil.copytree(vault, dest)
    path = dest / "snapshots" / sid
    manifest_path = path / "manifest.json"
    manifest = json.loads(manifest_path.read_bytes())
    entry = next(f for f in manifest["files"] if f["path"] == "github/records.json")
    target = path / "data" / entry["path"]
    records = json.loads(target.read_bytes())
    if not records["records"]:
        raise RuntimeError("no normalized records")
    # Change an existing normalized ID while leaving raw pages intact.
    records["records"][0]["id"] = 0
    data = json.dumps(records, indent=2).encode()
    target.write_bytes(data)
    entry.update(size=len(data), sha256=digest(data))
    manifest_path.write_text(json.dumps(manifest, indent=2))
    return dest


class ValidationError(Exception):
    """Only fixed diagnostic codes and numeric CLI exits may reach the report."""
    def __init__(self, code, cli_exit_code=None):
        super().__init__(code)
        self.code = code
        self.cli_exit_code = cli_exit_code


def require(condition, code):
    if not condition:
        raise ValidationError(code)


STAGES = ("authentication", "discovery", "authenticated_export", "anonymous_export",
          "control_comparison", "export_comparison", "offline_verify", "restore",
          "semantic_verify", "negative_auth", "credential_audit")


class Progress:
    def __init__(self, report):
        self.report = report
        report.update(status="incomplete", last_completed_stage=None, failed_stage=None,
                      error_type=None, error_code=None, cli_exit_code=None,
                      stages={stage: "pending" for stage in STAGES})

    def stage(self, name, action):
        self.report["stages"][name] = "running"
        try:
            result = action()
        except (Exception, KeyboardInterrupt) as exc:
            self.report["stages"][name] = "failed"
            if isinstance(exc, ValidationError):
                kind, code, cli = "validation", exc.code, exc.cli_exit_code
            elif isinstance(exc, subprocess.TimeoutExpired):
                kind, code, cli = "process", "timeout", None
            elif isinstance(exc, FileNotFoundError):
                kind, code, cli = "filesystem", "file_missing", None
            elif isinstance(exc, OSError):
                kind, code, cli = "io", "io_error", None
            elif isinstance(exc, (ValueError, KeyError, TypeError, IndexError)):
                kind, code, cli = "data", "invalid_data", None
            else:
                kind, code, cli = "internal", "unexpected_error", None
            self.report.update(status="failed", failed_stage=name, error_type=kind,
                               error_code=code, cli_exit_code=cli)
            raise
        self.report["stages"][name] = "passed"
        self.report["last_completed_stage"] = name
        return result


def compare_restored(dest, manifest):
    expected = set()
    for entry in manifest["files"]:
        relative = Path(entry["path"])
        require(not relative.is_absolute() and ".." not in relative.parts
                and bool(relative.parts) and relative.parts[0] == "github", "invalid_payload_path")
        expected.add(relative)
        file = dest / relative
        require(file.is_file(), "restored_file_missing")
        data = file.read_bytes()
        require(len(data) == entry["size"] and digest(data) == entry["sha256"],
                "restored_hash_mismatch")
    actual = {p.relative_to(dest) for p in dest.rglob("*") if p.is_file()}
    require(actual == expected, "restored_inventory_mismatch")


def execute(binary, root, token, report, progress):
    secret = token.encode()
    offline = clean_env()
    authenticated = dict(offline, **{TOKEN: token})

    def call(arguments, env=offline):
        result = run(binary, arguments, env)
        if secret in result.stdout + result.stderr:
            raise ValidationError("credential_leak")
        if result.returncode:
            raise ValidationError("cli_failed", result.returncode)
        return result.stdout

    def authenticate():
        status = call(["github", "auth", "status"], authenticated)
        require(status.startswith(b"Authenticated as ") and
                bool(status.removeprefix(b"Authenticated as ").strip()), "identity_missing")
        report["authenticated"] = True

    def discover():
        repos = json.loads(call(["github", "repos", "list"], authenticated))
        require(any(r["id"] == REPO_ID for r in repos), "target_not_discovered")
        repo = json.loads(call(["github", "repo", "show", "--repo", REPO], authenticated))
        require(repo["id"] == REPO_ID and repo["default_branch"] == "main",
                "repository_mismatch")
        report.update(discovery_target_found=True, repository_id=REPO_ID, default_branch="main")

    def export(mode, env):
        vault = root / mode
        call(["init", "--vault", vault])
        start = time.monotonic()
        output = call(["github", "metadata", "backup", "--repo", REPO, "--vault", vault], env)
        elapsed = round(time.monotonic() - start, 3)
        audit_tree(vault, secret)
        sid, path, manifest = snapshot(vault, output)
        report[mode] = dict(inspect(path, manifest), snapshot_id=sid, seconds=elapsed)
        return vault, sid, path, manifest

    progress.stage("authentication", authenticate)
    progress.stage("discovery", discover)
    vault, sid, path, manifest = progress.stage(
        "authenticated_export", lambda: export("authenticated", authenticated))
    _, _, anon_path, _ = progress.stage("anonymous_export", lambda: export("anonymous", offline))

    def controls():
        matches = compare_controls(path, manifest, token)
        report["control_matches"] = matches
        require(all(matches.values()), "control_mismatch")

    def compare_exports():
        fields = ("resource", "id", "number", "name", "title", "state", "tag_name")
        def comparable(p):
            records = json.loads((p / "data/github/records.json").read_bytes())["records"]
            return sorted(tuple(str(r.get(k)) for k in fields) for r in records)
        report["anonymous_normalized_match"] = comparable(path) == comparable(anon_path)
        report["anonymous_counts_match"] = (report["authenticated"]["raw_counts"] ==
                                             report["anonymous"]["raw_counts"])
        require(report["anonymous_normalized_match"] and report["anonymous_counts_match"],
                "export_mismatch")

    progress.stage("control_comparison", controls)
    progress.stage("export_comparison", compare_exports)
    progress.stage("offline_verify", lambda: call(["verify", "--vault", vault, "--snapshot", sid]))

    def restore():
        dest = root / "restore"
        args = ["restore", "--vault", vault, "--snapshot", sid, "--destination", dest]
        call(args + ["--dry-run"])
        require(not dest.exists(), "dry_run_created_destination")
        call(args)
        compare_restored(dest, manifest)
        repeat = run(binary, args, offline)
        require(secret not in repeat.stdout + repeat.stderr, "credential_leak")
        if repeat.returncode == 0:
            raise ValidationError("overwrite_allowed", repeat.returncode)
        report["offline_verify_restore"] = True

    def semantic():
        broken = semantic_copy(vault, root / "semantic-copy", sid)
        result = run(binary, ["verify", "--vault", broken, "--snapshot", sid], offline)
        require(secret not in result.stdout + result.stderr, "credential_leak")
        report["semantic_rejected"] = (result.returncode == 3 and
            b"inconsistent GitHub metadata payloads" in result.stderr)
        if not report["semantic_rejected"]:
            raise ValidationError("semantic_check_failed", result.returncode)

    def negative():
        invalid = "invalid-live-test-002"
        invalid_env = dict(offline, **{TOKEN: invalid})
        def expect_denied(args, env):
            result = run(binary, args, env)
            require(secret not in result.stdout + result.stderr and
                    invalid.encode() not in result.stdout + result.stderr, "credential_leak")
            if result.returncode != 6:
                raise ValidationError("unexpected_exit", result.returncode)
            return result.returncode
        report["invalid_auth_exit"] = expect_denied(["github", "auth", "status"], invalid_env)
        report["anonymous_list_exit"] = expect_denied(["github", "repos", "list"], offline)
        negative_vault = root / "negative"
        call(["init", "--vault", negative_vault])
        expect_denied(["github", "metadata", "backup", "--repo", REPO,
                       "--vault", negative_vault], invalid_env)
        require(not any((negative_vault / "snapshots").iterdir()), "unexpected_publication")
        report["invalid_backup_rejected"] = True

    progress.stage("restore", restore)
    progress.stage("semantic_verify", semantic)
    progress.stage("negative_auth", negative)
    progress.stage("credential_audit", lambda: audit_tree(root, secret))


def main(argv=None):
    if not __debug__:
        print("Run without Python optimization.")
        return 2
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/git-vault")
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args(argv)
    token = os.environ.get(TOKEN, "")
    if not token:
        print("Set GIT_VAULT_GITHUB_TOKEN securely in this terminal first.")
        return 2
    if args.report.exists():
        print("Report destination already exists.")
        return 2
    report = {"test": "LIVE TEST 002"}
    progress = Progress(report)
    try:
        with tempfile.TemporaryDirectory(prefix="git-vault-live-002-") as tmp:
            execute(args.binary.resolve(), Path(tmp), token, report, progress)
        report["status"] = "completed"
    except (Exception, KeyboardInterrupt):
        if report["failed_stage"] is None:
            report.update(status="failed", error_type="internal", error_code="unexpected_error")
    encoded = (json.dumps(report, indent=2, sort_keys=True) + "\n").encode()
    if token.encode() in encoded:
        print("Credential leakage detected; report withheld.")
        return 1
    try:
        with args.report.open("xb") as file:
            file.write(encoded)
    except OSError:
        print("Could not create report.")
        return 1
    print("Sanitized report written." if report["status"] == "completed" else
          "Validation failed; sanitized partial report written.")
    return 0 if report["status"] == "completed" else 1


if __name__ == "__main__":
    raise SystemExit(main())
