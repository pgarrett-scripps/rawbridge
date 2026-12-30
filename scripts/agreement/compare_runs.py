#!/usr/bin/env python3
"""Rows of two agreement runs side by side: gone, remaining, new.

    compare_runs.py OLD_DIR NEW_DIR

Each DIR holds one folder per vendor chunk with the rows.json agreement.py writes. A row is a
(field, kind) pair; its spectra and files are summed over the chunks. Prints a markdown table.
"""

import json
import sys
from pathlib import Path


def rows(run: Path) -> dict:
    out = {}
    for f in sorted(run.glob("*/rows.json")):
        if f.parent.name == "merged":
            continue
        for r in json.loads(f.read_text()):
            key = (r["field"], r["kind"])
            m = out.setdefault(key, {"spectra": 0, "files": set(), "reason": r["reason"], "example": r["example"]})
            m["spectra"] += r["spectra"]
            m["files"].update(r["files"])
            m["reason"] = m["reason"] or r["reason"]
    return out


def main():
    old, new = rows(Path(sys.argv[1])), rows(Path(sys.argv[2]))
    print("| Status | Field | Kind | Spectra before | Spectra now | Files now | Documented |")
    print("|---|---|---|---|---|---|---|")
    keys = sorted(set(old) | set(new), key=lambda k: (k in new and k in old, k not in old, -new.get(k, old.get(k))["spectra"]))
    for k in keys:
        status = "gone" if k not in new else "new" if k not in old else "remaining"
        o, n = old.get(k), new.get(k)
        print(f"| {status} | {k[0]} | {k[1]} | {o['spectra'] if o else ''} | {n['spectra'] if n else ''} "
              f"| {len(n['files']) if n else ''} | {'yes' if (n or o)['reason'] else ''} |")


if __name__ == "__main__":
    main()
