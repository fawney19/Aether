"""Compare API call sites retained by Vite. Only build a trusted baseline."""

import argparse
import os
import subprocess
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FRONTEND = ROOT / "frontend"
BASELINE = "74b7668a4b4bc7aa49ad383cdf79e8a40bec6f9d"


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("ref", nargs="?", default=BASELINE, help="trusted Vue revision to build")
    parser.add_argument("--json", action="store_true", help="include lists of mapped API templates")
    args = parser.parse_args()
    revision = subprocess.check_output(
        ["git", "rev-parse", "--verify", "--end-of-options", args.ref + "^{commit}"],
        cwd=ROOT, text=True,
    ).strip()
    with tempfile.TemporaryDirectory(prefix="aether-bundles-") as directory:
        work = Path(directory).resolve()
        archive = work / "baseline.tar"
        subprocess.run(["git", "archive", "-o", archive, revision, "frontend"], cwd=ROOT, check=True)
        subprocess.run(["tar", "-xf", archive], cwd=work, check=True)
        original = work / "frontend"
        (original / "node_modules").symlink_to(FRONTEND / "node_modules", target_is_directory=True)
        for label, source in (("main", original), ("vue", FRONTEND), ("react", FRONTEND / "react")):
            # Never write maps to the served frontend or its release directory.
            subprocess.run([
                source / "node_modules/.bin/vite", "build", "--logLevel", "error",
                "--sourcemap", "hidden", "--outDir", work / (label + "-build"),
            ], cwd=source, check=True, env=dict(os.environ, AETHER_BUILD_VERSION=revision[:9])
                           if label == "main" else None)
        command = ["node", "frontend/scripts/check-api-compatibility.mjs", revision, "--bundles", work]
        if args.json:
            command.append("--json")
        subprocess.run(command, cwd=ROOT, check=True)


if __name__ == "__main__":
    main()
