"""Fetch public Bruker BAF regression acquisitions at an immutable ProteoWizard revision.

ProteoWizard keeps its vendor-reader test data inside archives. Each archive is downloaded,
checked against its SHA-256, and only the named members are extracted, each checked against its
own SHA-256 and written to the path the manifest gives (never a path taken from the archive).
Output: corpus/public/. Licence: ProteoWizard repository, Apache-2.0.

    python3 scripts/fetch_public_fixtures.py
"""
import hashlib
import io
import json
import tarfile
import urllib.request
from pathlib import Path

root = Path(__file__).resolve().parent.parent
manifest = json.loads((root / "scripts/public-fixtures.json").read_text())
destination = root / "corpus/public"
base = (
    "https://raw.githubusercontent.com/ProteoWizard/pwiz/"
    + manifest["revision"]
    + "/pwiz/data/vendor_readers/"
)


def ok(path: Path, digest: str) -> bool:
    return path.exists() and hashlib.sha256(path.read_bytes()).hexdigest() == digest


for archive, spec in manifest["archives"].items():
    members = spec["members"]
    missing = [m for m, s in members.items() if not ok(destination / s["to"], s["sha256"])]
    if not missing:
        continue
    with urllib.request.urlopen(base + archive, timeout=120) as response:
        data = response.read()
    if hashlib.sha256(data).hexdigest() != spec["sha256"]:
        raise RuntimeError(f"Fixture digest mismatch: {archive}")
    with tarfile.open(fileobj=io.BytesIO(data), mode="r:bz2") as bundle:
        for member in missing:
            handle = bundle.extractfile(member)
            if handle is None:
                raise RuntimeError(f"Fixture missing from {archive}: {member}")
            content = handle.read()
            if hashlib.sha256(content).hexdigest() != members[member]["sha256"]:
                raise RuntimeError(f"Fixture digest mismatch: {member}")
            out = destination / members[member]["to"]
            out.parent.mkdir(parents=True, exist_ok=True)
            out.write_bytes(content)
            print(f"Verified {member}")
