"""`parity report-differences MATRIX`: every cell below tier C, grouped by cause.

Writes the generated appendix `docs/differences/matrix-cells.md`, which `docs/DIFFERENCES.md` links to. Each
cell gets exactly one cause from `RULES` (first match wins); a cell no rule matches is listed under
"Unclassified" so that a new difference cannot hide. Rules match on the fixture, cell, tier and the text of
the first difference, the candidate's stderr and the first differing line of the tier B comparison.
"""

from __future__ import annotations

import json
import re
from collections import Counter, defaultdict
from collections.abc import Callable
from dataclasses import dataclass
from pathlib import Path

TIER_ORDER = ["fail", "error", "UB", "E", "A(truncated)", "A", "B"]

# vendor -> per-area file that documents that reader
READER_DOC = {
    "thermo": "reader-thermo.md",
    "bruker": "reader-bruker.md",
    "waters": "reader-waters.md",
    "agilent": "reader-agilent.md",
    "sciex": "reader-sciex.md",
    "shimadzu": "reader-shimadzu.md",
    "mobilion": "reader-mobilion.md",
    "uimf": "reader-uimf.md",
}


@dataclass(frozen=True)
class Rule:
    id: str
    tiers: tuple[str, ...]
    title: str
    reason: str
    doc: str | Callable[[dict], str]
    match: Callable[[dict, str], bool]


def _files(cell: dict) -> dict:
    return cell.get("files") or {}


def _formats(cell: dict, tier: str | None = None) -> set[str]:
    return {f.get("format", "") for f in _files(cell).values() if tier is None or f.get("tier") == tier}


def _tier_b_lines(cell: dict) -> str:
    out = []
    for f in _files(cell).values():
        tb = f.get("tier_b") or {}
        out.append(str(tb.get("oracle", "")))
        out.append(str(tb.get("candidate", "")))
    return "\n".join(out)


def cell_text(key: str, cell: dict) -> str:
    cand = cell.get("candidate") or {}
    parts = [key, str(cell.get("first_difference") or ""), str(cand.get("stderr_tail") or "")]
    parts += [str(p) for p in cell.get("problems") or []]
    parts.append(_tier_b_lines(cell))
    return "\n".join(parts)


def _reader_doc(cell: dict) -> str:
    if cell.get("input_format") == "mzML":
        return "filters.md"
    if "baf" in cell.get("fixture", ""):
        return "reader-bruker-baf.md"
    return READER_DOC.get(cell.get("vendor", ""), "README")


def _a_doc(cell: dict) -> str:
    if cell.get("input_format") == "mzML" and "precursor" in cell.get("cell", ""):
        return "filters-precursor.md"
    return _reader_doc(cell)


def _fx(*names: str) -> Callable[[dict, str], bool]:
    return lambda c, t: c.get("fixture") in names


def _open_picking(c: dict, t: str) -> bool:
    """`peakPicking` on vendor input: the open picker runs by design where no centroids are stored."""
    return (
        c.get("input_format") != "mzML"
        and c.get("cell", "").startswith("peakPicking")
        and c.get("fixture") != "pwiz-waters-hdmse-short"
    )


RULES: list[Rule] = [
    # ---- below tier A
    Rule(
        "vendor-peakpicking-open-picker",
        ("fail",),
        "`peakPicking` on vendor input: open picker where the file stores no centroids",
        "Decision of 2026-12-21: `peakPicking vendor` returns the centroids stored in the file; where there are "
        "none (Thermo ion trap, Bruker BAF, Waters) it runs the local maximum picker, with a warning. "
        "`peakPicking true` and a bare `peakPicking` always run the local maximum picker. In both cases the "
        "processing method and the picked peaks differ from pwiz's by design. The diaPASEF `peakPicking vendor` "
        "cells are here too: their spectra match, and the `WindowGroup` digit keeps them below tier A.",
        "../DIFFERENCES.md#vendor-peak-picking",
        _open_picking,
    ),
    Rule(
        "thermo-non-ms-chromatograms",
        ("fail",),
        "Thermo: chromatograms of non-MS controllers missing",
        "pwiz writes `Pump Pressure n` chromatograms from non-MS controllers; sage-plus-raw reads only the MS "
        "controller, so they are missing (a warning is printed). Spectra match.",
        "reader-thermo.md",
        lambda c, t: c.get("vendor") == "thermo" and "chromatogramList/@count" in t,
    ),
    Rule(
        "thermo-fails-closed",
        ("fail",),
        "Thermo: reader fails closed on unverified scan modes",
        "Source CID energy (source-CID) is refused with a precise error instead of unverified output. Turbo "
        "scans (IT-HCD-SPS) are read since 2026-12-19, and `peakPicking` cells are listed under the open picker.",
        "reader-thermo.md",
        _fx("pwiz-thermo-it-hcd-sps", "pwiz-thermo-source-cid", "pwiz-thermo-ltqvelos"),
    ),
    Rule(
        "bruker-tsf-profile",
        ("fail",),
        "Bruker TSF: all-zero profile spectrum",
        "pwiz prefers TSF profile spectra (`HasProfileSpectra=1`); since sage-plus-tdf 0.3.0 they are read, but a "
        "profile with no nonzero sample fails closed: no reference shows whether the SDK then returns the edge "
        "samples or nothing.",
        "reader-bruker.md",
        lambda c, t: "all-zero profile spectrum" in t,
    ),
    Rule(
        "bruker-truncated-tdf",
        ("fail",),
        "Bruker TDF: frame truncated inside its scans",
        "`analysis.tdf_bin` ends before the first `Frames.NumScans` scans of a frame are whole; the SDK's answer "
        "for the missing scans is unverified, so the reader fails closed. A cut after them (the pwiz Hela_QC_PASEF "
        "copy) converts.",
        "reader-bruker.md",
        lambda c, t: "is truncated by the end of analysis.tdf_bin" in t,
    ),
    Rule(
        "bruker-windowgroup-ulp",
        ("fail",),
        "Bruker diaPASEF: `WindowGroup` userParam last digit",
        "1 of 64 numbers in the `WindowGroup` text userParams differs by 1 ulp: the SDK's last-bit arithmetic for "
        "1/K0 is unknown. Spectra, arrays and chromatograms match.",
        "reader-bruker.md",
        lambda c, t: "WindowGroup" in t,
    ),
    Rule(
        "bruker-tsf-pressure-unit",
        ("fail",),
        "Bruker TSF + `peakPicking vendor`: `Pressure` chromatogram unit",
        "On the `Pressure - [psi]` trace the oracle gives the intensity array the unit `pounds per square inch` "
        "(UO:0010052); the candidate writes no unit. Seen only on cells that convert (vendor-centroided TSF).",
        "filters-peakpicking.md",
        lambda c, t: "Pressure - [psi]" in t,
    ),
    Rule(
        "bruker-baf-vendor-centroiding",
        ("fail",),
        "Bruker BAF: vendor centroiding unverified",
        "Vendor centroiding of BAF line data has no oracle evidence; the reader fails closed when asked for centroids.",
        "reader-bruker-baf.md",
        lambda c, t: "Bruker BAF spectra is unverified" in t,
    ),
    Rule(
        "waters-masslynx-centroider",
        ("fail",),
        "Waters: MassLynx centroider not reconstructed",
        "`peakPicking vendor` on Waters profile (non-IMS) spectra needs the MassLynx centroider, which is not "
        "reconstructed; the reader fails closed.",
        "reader-waters.md",
        lambda c, t: "MassLynx centroider" in t,
    ),
    Rule(
        "waters-hdmse-picking",
        ("fail",),
        "Waters HDMSe: peak picking on drift spectra differs from pwiz",
        "pwiz falls back to the local maximum picker for ion mobility spectra; drift-bin m/z differ from MassLynx "
        "by up to 2e-7 relative, so picked peaks differ on 150 of 400 spectra. Since 2026-12-20 (one open picker "
        "for every vendor) `peakPicking` runs the open local maximum picker on these spectra and the output "
        "differs from pwiz; from 679cea5 until then it failed closed (exit code 1, no output).",
        "reader-waters.md",
        lambda c, t: c.get("fixture") == "pwiz-waters-hdmse-short" and "peakPicking" in c.get("cell", ""),
    ),
    # ---- error cells and oracle undefined behaviour
    Rule(
        "oracle-ub",
        ("UB",),
        "Oracle undefined behaviour",
        "The oracle crashes or writes uninitialised memory (`[[oracle_ub]]` in `parity/fixtures.toml`); the "
        "candidate fails cleanly. Never counted as pass or fail.",
        "../../parity/fixtures.toml",
        lambda c, t: True,
    ),
    Rule(
        "oracle-error-reproduced",
        ("E",),
        "Both fail with the same error",
        "The oracle exits non-zero without output; the candidate gives the same exit code and stderr. Tier E is a "
        "pass; it is below C only because there is no output to hash.",
        "../../parity/README.md",
        lambda c, t: True,
    ),
    # ---- tier A: semantic match, bytes differ
    Rule(
        "a-metadata-last-digit",
        ("A",),
        "Metadata value differs in the last digit",
        "A cvParam/userParam value (CCS, ion mobility limits, lowest observed m/z, msprefix score) prints with a "
        "different last digit (1-4 ulp): the vendor library's or pwiz's evaluation order is not reproduced bit "
        "for bit. Within the 1e-6 metadata tolerance.",
        _a_doc,
        lambda c, t: 'value="' in _tier_b_lines(c),
    ),
    Rule(
        "a-array-last-bits",
        ("A",),
        "Array values differ in the last bits",
        "Decoded m/z or intensity values differ in the last bits (for example 1464.872770320205 vs "
        "1464.8727703202057) because the vendor calibration arithmetic is reconstructed, not ported; the "
        "compressed payload and `encodedLength` change with them. Within the fixture tolerance.",
        _a_doc,
        lambda c, t: True,
    ),
    # ---- tier B: canonical text equal
    Rule(
        "b-creation-date",
        ("B",),
        "MS1/MS2/CMS1/CMS2 `CreationDate` header",
        "The header holds the conversion time. Everything else is byte-identical.",
        "ms12.md",
        lambda c, t: bool(_formats(c, "B") & {"MS1", "MS2", "CMS1", "CMS2"}),
    ),
    Rule(
        "b-input-location",
        ("B",),
        "Input location in the output",
        "`sourceFile/@location` (text: `location:`) names the input directory: `file:///Z:\\in` under the "
        "oracle's Wine, the staging directory natively. Index offsets, `indexListOffset` and `fileChecksum` "
        "shift with it. Everything else is byte-identical, including the zlib streams "
        "(C zlib backend; see the zlib note in DIFFERENCES.md).",
        "../../parity/README.md",
        lambda c, t: True,
    ),
]


def classify(key: str, cell: dict) -> Rule | None:
    text = cell_text(key, cell)
    for rule in RULES:
        if cell.get("tier") in rule.tiers and rule.match(cell, text):
            return rule
    return None


def _detail(cell: dict, rule: Rule | None) -> str:
    if cell.get("tier") == "UB":
        return str(cell.get("ub_reason") or "")
    if cell.get("tier") == "E":
        lines = [ln for ln in str((cell.get("candidate") or {}).get("stderr_tail") or "").splitlines() if ln.strip()]
        return lines[-1] if lines else ""
    if cell.get("tier") in ("B",):
        return ", ".join(sorted(f for f, v in _files(cell).items() if v.get("tier") == "B"))
    if cell.get("tier") == "A":
        for f in _files(cell).values():
            tb = f.get("tier_b") or {}
            if tb.get("first_difference_line"):
                return f"line {tb['first_difference_line']}: {str(tb.get('candidate', '')).strip()}"
    return str(cell.get("first_difference") or "")


def _cell_md(s: str, limit: int = 160) -> str:
    s = re.sub(r"\s+", " ", s).strip()
    if len(s) > limit:
        s = s[: limit - 3] + "..."
    return s.replace("|", "\\|")


def render(matrix: dict, matrix_path: str) -> str:
    cells: dict = matrix["cells"]
    groups: dict[tuple[str, str], list[tuple[str, dict]]] = defaultdict(list)
    rules_by_id = {r.id: r for r in RULES}
    below_c = 0
    for key, cell in sorted(cells.items()):
        if cell.get("tier") == "C":
            continue
        below_c += 1
        rule = classify(key, cell)
        if rule is None:
            groups[("unclassified", "")].append((key, cell))
            continue
        doc = rule.doc(cell) if callable(rule.doc) else rule.doc
        groups[(rule.id, doc)].append((key, cell))

    tiers = Counter(c.get("tier") for c in cells.values())
    out = [
        "# Parity cells below tier C (generated)",
        "",
        "Generated by `parity/parity report-differences` from a full parity matrix. Do not edit by hand; "
        "regenerate after a new full run:",
        "",
        "```",
        f"parity/parity report-differences {matrix_path} --out docs/differences/matrix-cells.md",
        "```",
        "",
        f"- Matrix generated: {matrix.get('generated', '?')}",
        f"- Candidate id: `{matrix.get('candidate_id', '?')}`",
        f"- Oracle: `{matrix.get('oracle_image', '?')}`",
        f"- Cells: {len(cells)} ("
        + ", ".join(f"{t}: {tiers[t]}" for t in ["C", *TIER_ORDER] if tiers.get(t))
        + f"); below tier C: {below_c}",
        "",
        "Tiers are defined in [parity/README.md](../../parity/README.md#tiers). The index of causes is "
        "[docs/DIFFERENCES.md](../DIFFERENCES.md).",
        "",
        "## Causes",
        "",
        "| Cause | Tier | Cells | Explained in |",
        "| --- | --- | --- | --- |",
    ]

    def order(item):
        (rid, doc), members = item
        tier = members[0][1].get("tier")
        return (TIER_ORDER.index(tier) if tier in TIER_ORDER else 99, rid, doc)

    ordered = sorted(groups.items(), key=order)
    for (rid, doc), members in ordered:
        rule = rules_by_id.get(rid)
        title = rule.title if rule else "Unclassified"
        tier = "/".join(sorted({c.get("tier", "?") for _, c in members}))
        link = f"[{Path(doc).name}]({doc})" if doc else "-"
        anchor = f"{rid}-{Path(doc).stem}".lower().replace(".", "")
        out.append(f"| [{title}](#{anchor}) | {tier} | {len(members)} | {link} |")
    out.append("")

    for (rid, doc), members in ordered:
        rule = rules_by_id.get(rid)
        anchor = f"{rid}-{Path(doc).stem}".lower().replace(".", "")
        title = rule.title if rule else "Unclassified"
        out.append(f'<a id="{anchor}"></a>')
        out.append("")
        out.append(f"## {title} ({Path(doc).name if doc else 'no rule'}, {len(members)} cells)")
        out.append("")
        if rule:
            out.append(rule.reason)
            out.append("")
            out.append(f"Explained in [{doc}]({doc}).")
        else:
            out.append("No rule in `parity/src/msparity/report.py` matches these cells: add one.")
        out.append("")
        out.append("| Cell | Tier | Detail |")
        out.append("| --- | --- | --- |")
        for key, cell in members:
            out.append(f"| `{key}` | {cell.get('tier')} | {_cell_md(_detail(cell, rule))} |")
        out.append("")
    return "\n".join(out)


def report_differences(matrix_path: Path, out: Path | None, label: str | None = None) -> int:
    matrix = json.loads(Path(matrix_path).read_text())
    text = render(matrix, label or str(matrix_path))
    if out is None:
        print(text)
    else:
        out.write_text(text)
        print(f"wrote {out}")
    unclassified = sum(1 for k, c in matrix["cells"].items() if c.get("tier") != "C" and classify(k, c) is None)
    if unclassified:
        print(f"{unclassified} cells below tier C match no rule (listed under Unclassified)")
    return 0
