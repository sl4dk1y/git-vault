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


def main():
    if not __debug__:
        print("Run without Python optimization.")
        return 2
    parser = argparse.ArgumentParser()
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/git-vault")
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    token = os.environ.get(TOKEN, "")
    if not token:
        print("Set GIT_VAULT_GITHUB_TOKEN securely in this terminal first.")
        return 2
    if args.report.exists():
        print("Report destination already exists.")
        return 2
    binary = args.binary.resolve()
    offline = clean_env()
    authenticated = dict(offline, **{TOKEN: token})
    report = {"test": "LIVE TEST 002", "status": "incomplete"}
    try:
        # Temporary directory is private by default. Raw data is never included in the report.
        with tempfile.TemporaryDirectory(prefix="git-vault-live-002-") as tmp:
            root = Path(tmp)
            def call(arguments, env=offline):
                result = run(binary, arguments, env)
                checked(result, token.encode())
                return result.stdout
            status = call(["github", "auth", "status"], authenticated)
            assert status.startswith(b"Authenticated as ")
            login = status.decode().strip().removeprefix("Authenticated as ")
            repos = json.loads(call(["github", "repos", "list"], authenticated))
            assert any(r["id"] == REPO_ID for r in repos)
            repo = json.loads(call(["github", "repo", "show", "--repo", REPO], authenticated))
            assert repo["id"] == REPO_ID and repo["default_branch"] == "main"
            report.update(authenticated=True, identity_verified=bool(login),
                          discovery_target_found=True, repository_id=REPO_ID, default_branch="main")
            snapshots = {}
            for mode, env in (("authenticated", authenticated), ("anonymous", offline)):
                vault = root / mode
                call(["init", "--vault", vault])
                start = time.monotonic()
                output = call(["github", "metadata", "backup", "--repo", REPO, "--vault", vault], env)
                elapsed = round(time.monotonic() - start, 3)
                audit_tree(vault, token.encode())
                sid, path, manifest = snapshot(vault, output)
                report[mode] = dict(inspect(path, manifest), snapshot_id=sid, seconds=elapsed)
                snapshots[mode] = (vault, sid, path, manifest)
            vault, sid, path, manifest = snapshots["authenticated"]
            report["control_matches"] = compare_controls(path, manifest, token)
            anon_path = snapshots["anonymous"][2]
            auth_records = json.loads((path / "data/github/records.json").read_bytes())["records"]
            anon_records = json.loads((anon_path / "data/github/records.json").read_bytes())["records"]
            def comparable(records):
                fields = ("resource", "id", "number", "name", "title", "state", "tag_name")
                return sorted(tuple(str(r.get(k)) for k in fields) for r in records)
            report["anonymous_normalized_match"] = comparable(auth_records) == comparable(anon_records)
            report["anonymous_counts_match"] = (report["authenticated"]["raw_counts"] ==
                                                  report["anonymous"]["raw_counts"])
            for p in (path, snapshots["anonymous"][2]):
                audit_tree(p, token.encode())
            call(["verify", "--vault", vault, "--snapshot", sid])
            dest = root / "restore"
            call(["restore", "--vault", vault, "--snapshot", sid, "--destination", dest, "--dry-run"])
            assert not dest.exists()
            call(["restore", "--vault", vault, "--snapshot", sid, "--destination", dest])
            for f in manifest["files"]:
                assert digest((dest / Path(f["path"]).relative_to("github")).read_bytes()) == f["sha256"]
            repeat = run(binary, ["restore", "--vault", vault, "--snapshot", sid, "--destination", dest], offline)
            checked_leak = token.encode() not in repeat.stdout + repeat.stderr
            assert repeat.returncode != 0 and checked_leak
            report["offline_verify_restore"] = True
            broken = semantic_copy(vault, root / "semantic-copy", sid)
            result = run(binary, ["verify", "--vault", broken, "--snapshot", sid], offline)
            if token.encode() in result.stdout + result.stderr:
                raise RuntimeError("credential leakage detected")
            report["semantic_rejected"] = (result.returncode == 3 and b"inconsistent GitHub metadata payloads" in result.stderr)
            assert report["semantic_rejected"]
            invalid_env = dict(offline, **{TOKEN: "invalid-live-test-002"})
            bad = run(binary, ["github", "auth", "status"], invalid_env)
            if token.encode() in bad.stdout + bad.stderr:
                raise RuntimeError("credential leakage detected")
            assert b"invalid-live-test-002" not in bad.stdout + bad.stderr
            report["invalid_auth_exit"] = bad.returncode
            assert bad.returncode == 6
            missing = run(binary, ["github", "repos", "list"], offline)
            assert token.encode() not in missing.stdout + missing.stderr
            report["anonymous_list_exit"] = missing.returncode
            assert missing.returncode == 6
            negative_vault = root / "negative"
            call(["init", "--vault", negative_vault])
            failed_backup = run(binary, ["github", "metadata", "backup", "--repo", REPO,
                                         "--vault", negative_vault], invalid_env)
            if token.encode() in failed_backup.stdout + failed_backup.stderr or b"invalid-live-test-002" in failed_backup.stdout + failed_backup.stderr:
                raise RuntimeError("credential leakage detected")
            assert failed_backup.returncode == 6
            assert not any((negative_vault / "snapshots").iterdir())
            report["invalid_backup_rejected"] = True
            report["status"] = "completed"
    except (Exception, KeyboardInterrupt):
        # Exception messages can contain response bodies or headers.
        report["status"] = "failed"
    encoded = (json.dumps(report, indent=2, sort_keys=True) + "\n").encode()
    if token.encode() in encoded:
        print("Credential leakage detected; report withheld.")
        return 1
    with args.report.open("xb") as file:
        file.write(encoded)
    print("Sanitized report written." if report["status"] == "completed" else "Validation failed; sanitized partial report written.")
    return 0 if report["status"] == "completed" else 1


if __name__ == "__main__":
    raise SystemExit(main())
