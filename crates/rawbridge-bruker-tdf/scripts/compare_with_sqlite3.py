#!/usr/bin/env python3
"""Compare MetadataDatabase dumps with SQLite, value for value.

Run the env-gated test first:
  RAWBRIDGE_TDF_DUMP_FILES=a.tdf:b.tdf RAWBRIDGE_TDF_DUMP_DIR=dir \
    cargo test -p rawbridge-bruker-tdf --lib dump_tables_from_env
then: python3 -I compare_with_sqlite3.py dir a.tdf b.tdf
Each table and view is read with `SELECT * FROM "name"` through python3's
sqlite3 module (opened read-only) and compared line by line. A view the reader
does not evaluate shows as UNSUPPORTED, not as a mismatch.
"""
import sqlite3
import struct
import sys
from pathlib import Path


def cell(v):
    if v is None:
        return "N"
    if isinstance(v, int):
        return f"I{v}"
    if isinstance(v, float):
        return "R" + struct.pack(">d", v).hex()
    if isinstance(v, str):
        return "T" + v.encode().hex()
    return "B" + bytes(v).hex()


def main():
    root = Path(sys.argv[1])
    failed = 0
    for n, path in enumerate(sys.argv[2:]):
        db = sqlite3.connect(f"file:{path}?mode=ro", uri=True)
        names = [r[0] for r in db.execute("SELECT name FROM sqlite_master WHERE type IN ('table','view') ORDER BY name")]
        total = 0
        for name in names:
            dump = root / str(n) / (name.encode().hex() + ".txt")
            with open(dump) as f:
                first = f.readline().rstrip("\n")
                if first.startswith("ERROR"):
                    print(f"{path}: {name}: reader {first}")
                    if "Unsupported" not in first:
                        failed += 1
                    continue
                cur = db.execute('SELECT * FROM "' + name.replace('"', '""') + '"')
                cols = "\t".join(d[0] for d in cur.description)
                rows = 0
                expect_header = first.startswith("COLUMNS ")
                if expect_header and first != "COLUMNS " + cols:
                    print(f"{path}: {name}: columns differ: {first!r} vs {cols!r}")
                    failed += 1
                    continue
                pending = None if expect_header else first
                bad = False
                for row in cur:
                    line = "\t".join(cell(v) for v in row)
                    got = pending if pending is not None else f.readline().rstrip("\n")
                    pending = None
                    if got != line:
                        print(f"{path}: {name}: row {rows} differs:\n  reader {got[:200]}\n  sqlite {line[:200]}")
                        bad = True
                        break
                    rows += 1
                if not bad and (pending or f.readline()):
                    print(f"{path}: {name}: reader has more rows than sqlite ({rows})")
                    bad = True
                failed += bad
                total += rows
                print(f"{path}: {name}: {rows} rows {'MISMATCH' if bad else 'equal'}")
        print(f"FILE {path}: {len(names)} objects, {total} rows compared")
    print(f"RESULT failed objects: {failed}")
    sys.exit(1 if failed else 0)


if __name__ == "__main__":
    main()
