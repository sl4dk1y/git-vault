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


if __name__ == "__main__":
    unittest.main()
