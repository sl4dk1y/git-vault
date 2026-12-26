"""Run the same local quality gates as GitHub Actions. Requires Python 3 and Rust."""
import os
from pathlib import Path
import shlex
import subprocess
import sys


def main():
    root = Path(__file__).resolve().parents[1]
    env = os.environ.copy()
    env["PYTHONDONTWRITEBYTECODE"] = "1"
    commands = [
        ["cargo", "fmt", "--all", "--", "--check"],
        ["cargo", "clippy", "--locked", "--workspace", "--all-targets", "--", "-D", "warnings"],
        ["cargo", "test", "--locked", "--workspace"],
        ["cargo", "build", "--locked", "--workspace"],
        ["git", "diff", "--check"],
        ["git", "diff", "--cached", "--check"],
        [sys.executable, "-m", "unittest", "discover", "-s", "scripts", "-p", "test_live_authenticated.py"],
    ]
    for command in commands:
        print("+", shlex.join(command), flush=True)
        try:
            subprocess.run(command, cwd=root, env=env, check=True)
        except (OSError, subprocess.CalledProcessError) as error:
            print(f"Quality gate failed: {error}", file=sys.stderr)
            return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
