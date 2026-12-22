#!/usr/bin/env python3
"""Steps of .github/workflows/release.yml, kept here so that they can be run and tested locally.

    release.py version [--tag vX.Y.Z]   print the version; fail if the published crates disagree
                                        with each other or with the tag
    release.py notes X.Y.Z [--draft]    print that version's CHANGELOG section (--draft: fall back to
                                        [Unreleased], for a dry run)
    release.py pack --binary B --version X.Y.Z --target T --out DIR
                                        write rawbridge-X.Y.Z-T.tar.gz (.zip for Windows)
"""
import argparse
import hashlib
import json
import re
import subprocess
import sys
import tarfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FEATURES = "hdf5-c-write,pwiz-zlib-bytes"
LICENCE_FILE = re.compile(r"^(LICEN[CS]E|COPYING|COPYRIGHT|NOTICE|UNLICENSE)([-._].*)?$", re.I)
# GitHub refuses a release body over 125000 characters.
MAX_NOTES = 120_000


def fail(message):
    sys.exit(f"error: {message}")


def cargo(*args):
    return subprocess.run(
        ["cargo", *args], cwd=ROOT, check=True, stdout=subprocess.PIPE, encoding="utf-8"
    ).stdout


def common_version(packages, members, tag=None):
    """The one version of the published workspace crates, which must be the tag's."""
    versions = {
        p["name"]: p["version"] for p in packages if p["id"] in members and p["publish"] != []
    }
    if len(set(versions.values())) != 1:
        fail(f"the published crates do not share one version: {versions}")
    version = next(iter(versions.values()))
    if tag is not None and tag != f"v{version}":
        fail(f"tag {tag} does not match the workspace version {version} (expected v{version})")
    return version


def changelog_section(text, version, draft=False):
    """The body under `## [version]`, without the heading."""
    names = [version] + (["Unreleased"] if draft else [])
    for name in names:
        match = re.search(
            rf"^## \[{re.escape(name)}\][^\n]*\n(.*?)(?=^## |\Z)", text, re.M | re.S
        )
        if match and match[1].strip():
            body = match[1].strip() + "\n"
            if len(body) > MAX_NOTES:
                fail(f"the CHANGELOG section of {name} is over {MAX_NOTES} characters")
            return body
    fail(f"CHANGELOG.md has no section '## [{version}]' with text")


def licence_files(package_dir):
    """Licence and notice files of a package, and of C sources it bundles."""
    found = [p for p in package_dir.iterdir() if p.is_file() and LICENCE_FILE.match(p.name)]
    if package_dir.name.startswith("hdf5-metno-src"):
        found += package_dir.glob("ext/hdf5/LICENSE")
    if package_dir.name.startswith(("zstd-sys", "libz-sys")):
        found += (p for p in package_dir.glob("*/*") if p.is_file() and LICENCE_FILE.match(p.name))
    return sorted(set(found))


def third_party_licences(packages):
    """One text: every linked package, then each distinct licence text once."""
    lines = [
        "Packages linked into the rawbridge binary, with their licence expressions.",
        "The texts follow; each lists the packages that ship it.",
        "",
    ]
    texts = {}
    for p in packages:
        label = f"{p['name']} {p['version']}"
        directory = Path(p["manifest_path"]).parent
        files = licence_files(directory)
        note = "" if files else "  (no licence file in the package)"
        lines.append(f"{label}: {p['license'] or 'see its licence file'}{note}")
        for f in files:
            text = f.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").strip()
            key = hashlib.sha256(text.encode()).digest()
            texts.setdefault(key, (text, []))[1].append(
                f"{label}: {f.relative_to(directory).as_posix()}"
            )
    for text, users in texts.values():
        lines += ["", "=" * 80, *users, "=" * 80, "", text]
    return "\n".join(lines) + "\n"


def linked_packages(target):
    """Packages of the release build for `target`, build dependencies included (they carry the
    bundled C sources)."""
    tree = cargo(
        "tree", "--locked", "-p", "rawbridge-cli", "--features", FEATURES, "--target", target,
        "-e", "normal,build", "--prefix", "none", "--format", "{p}",
    )
    wanted = {tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}
    metadata = json.loads(
        cargo("metadata", "--locked", "--format-version", "1", "--features", "rawbridge-cli/hdf5-c-write")
    )
    packages = [p for p in metadata["packages"] if (p["name"], f"v{p['version']}") in wanted]
    if len(packages) != len(wanted):
        missing = wanted - {(p["name"], f"v{p['version']}") for p in packages}
        fail(f"not in cargo metadata: {sorted(missing)}")
    return sorted(packages, key=lambda p: (p["name"], p["version"]))


def write_archive(out, name, files, windows):
    """`files` is (path or bytes, name in the archive, executable)."""
    path = Path(out) / f"{name}.{'zip' if windows else 'tar.gz'}"
    path.parent.mkdir(parents=True, exist_ok=True)
    staging = path.parent / f".{name}"
    staging.mkdir()
    entries = []
    for source, arcname, executable in files:
        data = source if isinstance(source, bytes) else Path(source).read_bytes()
        local = staging / arcname
        local.write_bytes(data)
        local.chmod(0o755 if executable else 0o644)
        entries.append((local, f"{name}/{arcname}", executable))
    if windows:
        with zipfile.ZipFile(path, "w", zipfile.ZIP_DEFLATED) as z:
            for local, arcname, _ in entries:
                z.write(local, arcname)
    else:

        def owner(info):
            info.uid = info.gid = 0
            info.uname = info.gname = "root"
            return info

        with tarfile.open(path, "w:gz") as t:
            for local, arcname, executable in entries:
                info = owner(t.gettarinfo(local, arcname))
                info.mode = 0o755 if executable else 0o644
                with local.open("rb") as f:
                    t.addfile(info, f)
    for local, _, _ in entries:
        local.unlink()
    staging.rmdir()
    return path


def pack(binary, version, target, out):
    windows = "windows" in target
    licences = third_party_licences(linked_packages(target)).encode()
    files = [
        (binary, "rawbridge.exe" if windows else "rawbridge", True),
        (ROOT / "README.md", "README.md", False),
        (ROOT / "CHANGELOG.md", "CHANGELOG.md", False),
        (ROOT / "LICENSE", "LICENSE", False),
        (ROOT / "NOTICE", "NOTICE", False),
        (licences, "THIRD-PARTY-LICENSES.txt", False),
    ]
    return write_archive(out, f"rawbridge-{version}-{target}", files, windows)


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    commands = parser.add_subparsers(dest="command", required=True)
    c = commands.add_parser("version")
    c.add_argument("--tag")
    c = commands.add_parser("notes")
    c.add_argument("version")
    c.add_argument("--draft", action="store_true")
    c = commands.add_parser("pack")
    for option in ("--binary", "--version", "--target", "--out"):
        c.add_argument(option, required=True)
    args = parser.parse_args()
    if args.command == "version":
        metadata = json.loads(cargo("metadata", "--locked", "--no-deps", "--format-version", "1"))
        print(common_version(metadata["packages"], metadata["workspace_members"], args.tag))
    elif args.command == "notes":
        text = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8")
        sys.stdout.reconfigure(encoding="utf-8")
        print(changelog_section(text, args.version, args.draft), end="")
    else:
        print(pack(args.binary, args.version, args.target, args.out))


if __name__ == "__main__":
    main()
