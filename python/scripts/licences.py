"""Write python/THIRD-PARTY-LICENSES.txt: the licences of every package in the wheel.

Run it before `maturin build`; the wheel takes the file along. It uses the generator of the
release archives (scripts/release.py) on this package's dependencies.
"""

import json
import subprocess
import sys
from pathlib import Path

PYTHON = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(PYTHON.parent / "scripts"))

from release import third_party_licences  # noqa: E402


def cargo(*args: str) -> str:
    """Return the output of a cargo command in the Python crate."""
    run = subprocess.run(
        ["cargo", *args, "--locked"], cwd=PYTHON, check=True, stdout=subprocess.PIPE, text=True
    )
    return run.stdout


def main() -> None:
    """Write the file. Every platform's packages are in it, so one text fits all wheels."""
    tree = cargo("tree", "--target", "all", "-e", "normal,build", "--prefix", "none", "-f", "{p}")
    wanted = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    metadata = json.loads(cargo("metadata", "--format-version", "1"))
    packages = [
        p
        for p in metadata["packages"]
        if (p["name"], f"v{p['version']}") in wanted and p["name"] != "rawbridge-python"
    ]
    assert len(packages) == len(wanted) - 1
    packages.sort(key=lambda p: (p["name"], p["version"]))
    text = third_party_licences(packages).replace("the rawbridge binary", "the rawbridge wheel")
    path = PYTHON / "THIRD-PARTY-LICENSES.txt"
    path.write_text(text, encoding="utf-8", newline="\n")
    print(f"{path}: {len(packages)} packages, {len(text) // 1024} KiB")


if __name__ == "__main__":
    main()
