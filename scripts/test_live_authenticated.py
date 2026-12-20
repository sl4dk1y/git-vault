"""Offline checks for the local validation harness."""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import live_authenticated as live


class HarnessTests(unittest.TestCase):
    def test_environment_is_scrubbed(self):
        with patch.dict(live.os.environ, {live.TOKEN: "synthetic", "GH_TOKEN": "synthetic",
                                         "GITHUB_TOKEN": "synthetic", "RUST_LOG": "trace"}):
            env = live.clean_env()
        for key in (live.TOKEN, "GH_TOKEN", "GITHUB_TOKEN", "RUST_LOG"):
            self.assertNotIn(key, env)

    def test_secret_output_rejected(self):
        import subprocess
        result = subprocess.CompletedProcess([], 0, b"synthetic", b"")
        with self.assertRaises(RuntimeError):
            live.checked(result, b"synthetic")

    def test_semantic_copy_preserves_original_and_updates_hash(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            vault = root / "vault"
            snap = vault / "snapshots" / "example"
            data = snap / "data/github/records.json"
            data.parent.mkdir(parents=True)
            data.write_text(json.dumps({"records": [{"id": 12, "resource": "labels"}]}))
            manifest = {"files": [{"path": "github/records.json"}]}
            (snap / "manifest.json").write_text(json.dumps(manifest))
            copy = live.semantic_copy(vault, root / "copy", "example")
            changed = copy / "snapshots/example/data/github/records.json"
            entry = json.loads((copy / "snapshots/example/manifest.json").read_text())["files"][0]
            self.assertEqual(entry["sha256"], hashlib.sha256(changed.read_bytes()).hexdigest())
            self.assertEqual(entry["size"], changed.stat().st_size)
            self.assertEqual(json.loads(data.read_text())["records"][0]["id"], 12)
            self.assertEqual(json.loads(changed.read_text())["records"][0]["id"], 0)

    def test_endpoint_rejected_before_network(self):
        with self.assertRaises(RuntimeError):
            live.control("/repos/other/project", "synthetic")

# Integration-style harness checks with an in-memory CLI and API substitute.
class MockHarnessTests(unittest.TestCase):
    def exercise(self, failure=None, mismatch=False):
        import shutil
        import subprocess
        import uuid
        from contextlib import redirect_stdout
        from io import StringIO

        token = "synthetic-pat-never-report"
        sid = "5dfc93d1-d02f-4fe4-8633-c90c1b68ec8e"
        def result(code=0, out=b"", err=b""):
            return subprocess.CompletedProcess([], code, out, err)

        def fake_run(binary, args, env):
            args = list(map(str, args))
            if args[:3] == ["github", "auth", "status"]:
                return result(6) if env.get(live.TOKEN) == "invalid-live-test-002" else result(out=b"Authenticated as owner\n")
            if args[:3] == ["github", "repos", "list"]:
                return result(out=json.dumps([{"id": live.REPO_ID}]).encode()) if live.TOKEN in env else result(6)
            if args[:3] == ["github", "repo", "show"]:
                return result(out=json.dumps({"id": live.REPO_ID, "default_branch": "main"}).encode())
            if args[0] == "init":
                (Path(args[2]) / "snapshots").mkdir(parents=True)
                return result()
            if args[:3] == ["github", "metadata", "backup"]:
                if env.get(live.TOKEN) == "invalid-live-test-002":
                    return result(6)
                vault = Path(args[-1])
                snap = vault / "snapshots" / sid
                data = snap / "data"
                raw = b'[{"id":12,"name":"label"}]'
                normalized = b'{"records":[{"resource":"labels","id":12,"name":"label"}]}'
                files = []
                for name, content in (("github/raw/labels-000001.json", raw), ("github/records.json", normalized)):
                    f = data / name
                    f.parent.mkdir(parents=True, exist_ok=True)
                    f.write_bytes(content)
                    files.append({"path": name, "size": len(content), "sha256": live.digest(content)})
                manifest = {"schema_version": 4, "source": {"kind": "github-metadata"}, "files": files,
                            "github": {"repository_id": live.REPO_ID, "completeness": "complete",
                                       "inventory": [{"path": files[0]["path"], "sha256": files[0]["sha256"],
                                                      "resource": "labels", "record_count": 1,
                                                      "endpoint": "/repos/" + live.REPO + "/labels"}]}}
                (snap / "manifest.json").write_text(json.dumps(manifest))
                return result(out=("Created complete GitHub metadata snapshot " + sid + "\n").encode())
            if args[0] == "verify":
                vault = Path(args[2])
                return result(3, err=b"inconsistent GitHub metadata payloads") if vault.name == "semantic-copy" else result()
            if args[0] == "restore":
                self.assertNotIn(live.TOKEN, env)
                dest = Path(args[args.index("--destination") + 1])
                if "--dry-run" in args:
                    return result()
                if failure == "cli":
                    return result(5, err=b"sensitive diagnostic")
                if failure == "restore":
                    return result(5, err=token.encode())
                if dest.exists():
                    return result(2)
                vault = Path(args[2])
                shutil.copytree(vault / "snapshots" / sid / "data", dest)
                if failure == "hash":
                    (dest / "github/records.json").write_bytes(b"corrupt")
                return result()
            raise RuntimeError("unexpected mock call")

        with tempfile.TemporaryDirectory() as tmp:
            report = Path(tmp) / "report.json"
            with patch.dict(live.os.environ, {live.TOKEN: token}), \
                 patch.object(live, "run", side_effect=fake_run), \
                 patch.object(live, "control", return_value=[{"id": 13 if mismatch else 12, "name": "label"}]), \
                 redirect_stdout(StringIO()):
                code = live.main(["--report", str(report)])
            text = report.read_text()
            self.assertNotIn(token, text)
            return code, json.loads(text)

    def test_complete_mock_run_and_restored_paths(self):
        code, report = self.exercise()
        self.assertEqual(code, 0)
        self.assertEqual(report["status"], "completed")
        self.assertEqual(report["last_completed_stage"], "credential_audit")
        self.assertTrue(report["semantic_rejected"])

    def test_restore_failure_has_safe_diagnostics(self):
        code, report = self.exercise("restore")
        self.assertEqual(code, 1)
        self.assertEqual(report["failed_stage"], "restore")
        self.assertEqual(report["error_code"], "credential_leak")
        self.assertEqual(report["last_completed_stage"], "offline_verify")
        self.assertEqual(report["stages"]["semantic_verify"], "pending")

    def test_cli_failure_reports_only_safe_code_and_exit(self):
        code, report = self.exercise("cli")
        self.assertEqual(code, 1)
        self.assertEqual(report["error_code"], "cli_failed")
        self.assertEqual(report["cli_exit_code"], 5)
        self.assertNotIn("sensitive diagnostic", json.dumps(report))

    def test_restored_hash_mismatch(self):
        code, report = self.exercise("hash")
        self.assertEqual(code, 1)
        self.assertEqual(report["error_code"], "restored_hash_mismatch")

    def test_control_mismatch_never_completes(self):
        code, report = self.exercise(mismatch=True)
        self.assertEqual(code, 1)
        self.assertEqual(report["failed_stage"], "control_comparison")
        self.assertEqual(report["status"], "failed")


if __name__ == "__main__":
    unittest.main()
