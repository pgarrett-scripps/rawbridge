"""Fetch the public BAF acquisitions of fixtures.json into <root>/baf/ (default
~/Data/public/rawbridge, or the first argument). Each archive is checked against its
SHA-256 before anything is extracted. The RAR archive (PXD078006) needs `bsdtar`
(libarchive-tools) on PATH. Run with `python3 -I fetch.py [ROOT]`.
"""
import hashlib
import json
import pathlib
import shutil
import subprocess
import sys
import tempfile
import urllib.request
import zipfile

HERE = pathlib.Path(__file__).resolve().parent


def sha256(path):
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def download(url, dest, want):
    if dest.exists() and sha256(dest) == want:
        return
    tmp = dest.with_suffix(dest.suffix + ".part")
    with urllib.request.urlopen(url, timeout=120) as r, open(tmp, "wb") as f:
        shutil.copyfileobj(r, f, 1 << 20)
    got = sha256(tmp)
    if got != want:
        tmp.unlink()
        sys.exit(f"{url}: SHA-256 {got}, expected {want}")
    tmp.rename(dest)


def extract(archive, into):
    into.mkdir(parents=True, exist_ok=True)
    if archive.suffix == ".zip":
        with zipfile.ZipFile(archive) as z:
            for m in z.infolist():
                # Some deposits (MTBLS14041) store Windows separators in member names.
                name = pathlib.PurePosixPath(m.filename.replace("\\", "/"))
                if name.parts[0] == "__MACOSX" or ".." in name.parts or name.is_absolute():
                    continue
                if m.is_dir() or m.filename.endswith(("/", "\\")):
                    continue
                dest = into.joinpath(*name.parts)
                dest.parent.mkdir(parents=True, exist_ok=True)
                with z.open(m) as src, open(dest, "wb") as out:
                    shutil.copyfileobj(src, out, 1 << 20)
    else:
        subprocess.run(["bsdtar", "-xf", str(archive), "-C", str(into)], check=True)


def main():
    root = pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else "~/Data/public/rawbridge").expanduser() / "baf"
    spec = json.loads((HERE / "fixtures.json").read_text())
    for fx in spec["fixtures"]:
        target = root / fx["dir"]
        if fx.get("archive_sha256") is None:
            print(f"{fx['id']}: not fetched automatically ({fx['note']})")
            continue
        if target.exists():
            print(f"{fx['id']}: {target} exists")
            continue
        acc = root / fx["accession"]
        acc.mkdir(parents=True, exist_ok=True)
        archive = acc / fx["url"].rsplit("/", 1)[1]
        download(fx["url"], archive, fx["archive_sha256"])
        with tempfile.TemporaryDirectory(dir=acc) as tmp:
            tmp = pathlib.Path(tmp)
            extract(archive, tmp)
            members = fx["members"]
            target.mkdir(parents=True)
            if isinstance(members, dict):
                for src, dst in members.items():
                    shutil.copy2(tmp / src, target / dst)
            else:
                top = tmp / target.name
                for p in top.iterdir():
                    if p.name == "analysis.sqlite":
                        continue
                    shutil.move(str(p), target / p.name)
        print(f"{fx['id']}: {target}")


if __name__ == "__main__":
    main()
