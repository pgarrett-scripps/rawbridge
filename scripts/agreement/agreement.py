#!/usr/bin/env python3
"""Agreement test: the library and `rawbridge convert` give the same spectra for every local file.

For every vendor file under a data folder it compares, field by field and spectrum by spectrum:

  (a) `rawbridge::Run`, as JSON lines from `cargo run --example agreement_dump`, with the settings
      that match msconvert's defaults (no vendor centroiding, one spectrum per mobility scan);
  (b) the mzML `rawbridge convert` writes for the same spectra, read by the small parser below, which
      takes the file literally and shares no code with rawbridge.

Each difference is a row: field, kind, a count of spectra and files, one example. A difference
that is known and documented is listed in KNOWN with its reason and counted apart; every other
row is a finding. Nothing here fixes anything.

    agreement.py --dump BIN --rawbridge BIN --out DIR [--limit N] [--data DIR] [FILE ...]

Python 3 and numpy only.
"""

from __future__ import annotations

import argparse
import base64
import collections
import json
import math
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time
import xml.etree.ElementTree as ET
import zlib
from pathlib import Path

import numpy as np

NS = "{http://psi.hupo.org/ms/mzml}"

# Library settings that match `rawbridge convert`'s defaults (msconvert's).
SETTINGS = {"combine_ion_mobility_spectra": False, "thermo": {"centroid": False, "include_sim": False}}

# The vendor inputs: suffix of a file or folder, and whether it is a folder.
SUFFIXES = (".raw", ".d", ".wiff", ".wiff2", ".lcd", ".uimf", ".mbi")
# Top folders of the data folder that are not test inputs (another session's sampling scratch).
SKIP = {"random"}

# Known, documented differences: (field, kind, condition on the pair, reason). The condition gets
# (library value, convert value, library spectrum, convert spectrum, format).
KNOWN = [
    (
        "ms_level",
        "differs",
        lambda a, b, sa, sb, f: b is None and a == 1,
        "the library gives MS level 1 to a mass spectrum whose file states none (Spectrum::ms_level docs)",
    ),
    (
        "ms_level",
        "differs",
        lambda a, b, sa, sb, f: b == 0 and a == 1,
        "msconvert writes MS level 0 for Shimadzu single quadrupole scans; the library gives 1 (Spectrum::ms_level docs)",
    ),
    (
        "ms_level",
        "missing_in_convert",
        lambda a, b, sa, sb, f: a == 0 and b is None,
        "a spectrum that is not a mass spectrum (diode array, UV) has MS level 0 in the library; msconvert writes none (Spectrum::ms_level docs)",
    ),
    (
        "precursors",
        "count",
        lambda a, b, sa, sb, f: sa.get("ms_level") == 1 and len(a) == 0,
        "msconvert writes a precursor for Shimadzu triple quadrupole MS1 scans; the library none (msc.rs convert)",
    ),
    (
        "precursors.selected_mz",
        "missing_in_library",
        lambda a, b, sa, sb, f: True,
        "a placeholder selected m/z (all-ion fragmentation, UIMF, constant neutral loss) is None in the library (msc.rs is_placeholder)",
    ),
    (
        "scan_ion_mobility",
        "missing_in_library",
        lambda a, b, sa, sb, f: sa.get("ion_mobility") is not None or sa["native_id"].startswith("merged="),
        "a spectrum with per-peak mobility, or a combined frame, has no scan mobility (msconvert writes the middle of the range)",
    ),
    # Moved here by the lead on 2026-12-29 after the first table (audits/agreement-7e8d1c8e-2026-12-29.md).
    (
        "precursors.intensity",
        "missing_in_library",
        lambda a, b, sa, sb, f: f == "Thermo RAW",
        "Thermo: the library gives no precursor intensity where msconvert writes one (lead, 2026-12-29)",
    ),
    (
        "spectrum",
        "missing_in_convert (SRM spectrum MS2)",
        lambda a, b, sa, sb, f: f == "Thermo RAW",
        "Thermo SRM scans are spectra in the library; msconvert writes them as chromatograms (lead, 2026-12-29)",
    ),
    (
        "base_peak_mz",
        "differs",
        lambda a, b, sa, sb, f: abs(b) < 1e-3,
        "msconvert writes a base peak m/z of about 7e-08 (no m/z); the library takes it from the peaks (msc.rs base_peak_mz)",
    ),
    (
        "base_peak_mz",
        "missing_in_library",
        lambda a, b, sa, sb, f: b == 0.0,
        "msconvert writes base peak m/z 0 (no m/z); the library has None (msc.rs base_peak_mz)",
    ),
    (
        "intensity",
        "values",
        lambda a, b, sa, sb, f: f == "UIMF" and same_peaks(sa, sb),
        "UIMF: points of equal m/z come in another order; the same (m/z, intensity) pairs (lead, 2026-12-29)",
    ),
    (
        "precursors.isolation_lower_offset",
        "missing_in_convert",
        lambda a, b, sa, sb, f: f == "Thermo RAW",
        "Thermo scan whose file states no isolation width: the library and msconvert fill the offsets differently (lead, 2026-12-29)",
    ),
    (
        "precursors.isolation_upper_offset",
        "missing_in_convert",
        lambda a, b, sa, sb, f: f == "Thermo RAW",
        "Thermo scan whose file states no isolation width: the library and msconvert fill the offsets differently (lead, 2026-12-29)",
    ),
    (
        "precursors.isolation_lower_offset",
        "missing_in_library",
        lambda a, b, sa, sb, f: f == "Thermo RAW",
        "Thermo scan whose file states no isolation width: the library and msconvert fill the offsets differently (lead, 2026-12-29)",
    ),
    (
        "precursors.isolation_upper_offset",
        "missing_in_library",
        lambda a, b, sa, sb, f: f == "Thermo RAW",
        "Thermo scan whose file states no isolation width: the library and msconvert fill the offsets differently (lead, 2026-12-29)",
    ),
    (
        "mz",
        "length",
        lambda a, b, sa, sb, f: sa.get("ms_level") == 0 and len(b) == 0,
        "a UV spectrum without MS level: the library reads its points, msconvert's mzML has none (lead, 2026-12-29)",
    ),
    (
        "intensity",
        "length",
        lambda a, b, sa, sb, f: sa.get("ms_level") == 0 and len(b) == 0,
        "a UV spectrum without MS level: the library reads its points, msconvert's mzML has none (lead, 2026-12-29)",
    ),
    # The lead's verdicts on the rerun of b1cdf91f (audits/agreement-b1cdf91f.md, 2026-12-29).
    (
        "precursors.collision_energy",
        "differs",
        lambda a, b, sa, sb, f: f == "Thermo RAW" and has_etd(sb),
        "Thermo EThcD: the library gives the HCD energy; msconvert's value is the ETD reaction time (reader-thermo.md 3)",
    ),
    (
        "precursors.collision_energy",
        "missing_in_library",
        lambda a, b, sa, sb, f: f == "Thermo RAW" and has_etd(sb),
        "Thermo ETD: msconvert's collision energy is the ETD reaction time, not an energy (reader-thermo.md 3)",
    ),
    (
        "precursors.isolation_target_mz",
        "differs",
        lambda a, b, sa, sb, f: f == "Thermo RAW" and (sa.get("ms_level") or 0) >= 3,
        "Thermo SPS MS3: the library gives the MS3 stage's own isolation (reader-thermo.md 6)",
    ),
    (
        "precursors.selected_mz",
        "differs",
        lambda a, b, sa, sb, f: f == "Thermo RAW" and (sa.get("ms_level") or 0) >= 3,
        "Thermo SPS MS3: the library gives the MS3 stage's own isolation (reader-thermo.md 6)",
    ),
    (
        "precursors.spectrum_ref",
        "missing_in_convert",
        lambda a, b, sa, sb, f: f == "Thermo RAW",
        "Thermo DIA: the library names the survey scan the file links; msconvert none (reader-thermo.md 6)",
    ),
    (
        "rt",
        "missing_in_convert",
        lambda a, b, sa, sb, f: a == 0.0,
        "SCIEX spectrum without a time reads rt 0.0 in the library; known, after 0.1.0 (A5)",
    ),
    (
        "tic",
        "missing_in_library",
        lambda a, b, sa, sb, f: f.startswith("Bruker") and sa["native_id"].startswith("frame="),
        "timsTOF mobility scan: msconvert writes the whole frame's TIC on every scan; not the scan's, so None (lead, O-bruker-3)",
    ),
    (
        "base_peak_intensity",
        "missing_in_library",
        lambda a, b, sa, sb, f: f.startswith("Bruker") and sa["native_id"].startswith("frame="),
        "timsTOF mobility scan: msconvert writes the whole frame's base peak on every scan (lead, O-bruker-3)",
    ),
    (
        "precursors.collision_energy_is_normalized",
        "differs",
        lambda a, b, sa, sb, f: f == "Thermo RAW" and a is True and b is False,
        "Thermo: the library marks a normalized collision energy by the trailer's rule (O-fixes); msconvert never states it",
    ),
    (
        "precursors.activation",
        "differs",
        lambda a, b, sa, sb, f: f == "Thermo RAW" and len(a) > len(b),
        "Thermo: the library states dissociation methods (e.g. PTCR) that msconvert leaves out (O-library-3)",
    ),
    (
        "injection_time_ms",
        "missing_in_library",
        lambda a, b, sa, sb, f: b == 0.0,
        "an injection time of 0 is no time: None in the library (rule 5)",
    ),
    (
        "mass_analyzer",
        "differs",
        lambda a, b, sa, sb, f: f == "Shimadzu LCD" and a == "MS:1000081",
        "Shimadzu quadrupole scans: the analyzer that recorded them (O-vendors-3)",
    ),
    (
        "spectrum_type",
        "differs",
        lambda a, b, sa, sb, f: f == "Shimadzu LCD",
        "Shimadzu neutral loss and precursor ion scans have their own spectrum type (O-vendors-1)",
    ),
    (
        "precursors.isolation_target_mz",
        "missing_in_library",
        lambda a, b, sa, sb, f: f == "Shimadzu LCD" and sa.get("spectrum_type") in ("precursor ion spectrum", "constant neutral loss spectrum"),
        "Shimadzu precursor ion and neutral loss scans select no precursor (O-vendors-1)",
    ),
    (
        "scan_window",
        "missing_in_library",
        lambda a, b, sa, sb, f: b is not None and b[0] >= b[1],
        "an impossible scan window (lower >= upper) is None in the library (O-vendors-3)",
    ),
    # The lead's expected differences after the waters, agilent and sciex fixes (2026-12-29).
    (
        "tic",
        "differs",
        lambda a, b, sa, sb, f: f == "Agilent MassHunter" and one_scale_factor(sa, sb),
        "Agilent Q-TOF: the library states the TIC without msconvert's ChromScaleFactor (lead, 2026-12-29)",
    ),
    (
        "base_peak_intensity",
        "differs",
        lambda a, b, sa, sb, f: f == "Agilent MassHunter" and one_scale_factor(sa, sb),
        "Agilent Q-TOF: the library states the base peak intensity without msconvert's ChromScaleFactor (lead, 2026-12-29)",
    ),
    (
        "tic",
        "missing_in_library",
        lambda a, b, sa, sb, f: f == "Waters RAW" and drift_bin(sa),
        "Waters drift bin: the whole scan's TIC is not the bin's, so None (lead, 2026-12-29)",
    ),
    (
        "tic",
        "differs",
        lambda a, b, sa, sb, f: f == "Waters RAW" and a is not None and b is not None and abs(a - b) <= 0.5,
        "Waters: msconvert rounds the TIC to an integer; the library does not (lead, 2026-12-29)",
    ),
    (
        "precursors.selected_mz",
        "differs",
        lambda a, b, sa, sb, f: f == "Waters RAW" and near(a, b, 1e-5),
        "Waters: full precision in the library, msconvert rounds (lead, 2026-12-29)",
    ),
    (
        "precursors.isolation_target_mz",
        "differs",
        lambda a, b, sa, sb, f: f == "Waters RAW" and near(a, b, 1e-5),
        "Waters: full precision in the library, msconvert rounds (lead, 2026-12-29)",
    ),
    (
        "precursors.collision_energy",
        "differs",
        lambda a, b, sa, sb, f: f == "Waters RAW" and near(a, b, 1e-4),
        "Waters: full precision in the library, msconvert rounds (lead, 2026-12-29)",
    ),
    (
        "mz",
        "values",
        lambda a, b, sa, sb, f: f.startswith("SCIEX") and cut_by_msconvert(a, b),
        "SCIEX grid scan: the library's m/z is up to 0.001 higher where msconvert cuts it (lead, 2026-12-29)",
    ),
    # The lead's verdicts on the rerun of 810cedfc (2026-12-29).
    (
        "precursors.intensity",
        "missing_in_library",
        lambda a, b, sa, sb, f: f == "Agilent MassHunter",
        "Agilent: msconvert's precursor intensity is the MS2 spectrum's sum; None in the library (O-vendors-2)",
    ),
    (
        "base_peak_mz",
        "differs",
        lambda a, b, sa, sb, f: f.startswith("SCIEX") and 0 <= a - b <= 0.0011,
        "SCIEX grid scan: the base peak m/z up to 0.001 above where msconvert cuts it (lead, 2026-12-29)",
    ),
    (
        "mass_analyzer",
        "missing_in_library",
        lambda a, b, sa, sb, f: sa.get("ms_level") == 0,
        "a diode array spectrum has no mass analyzer (msc.rs convert)",
    ),
    # The two Thermo rows left at d4e4c6c2, and one a longer run shows (2026-12-31).
    (
        "precursors",
        "count",
        lambda a, b, sa, sb, f: f == "Thermo RAW" and sa["ms_level"] >= 3 and len(a) == 1 and len(b) > 1 and last_stage(a[0], b),
        "Thermo MS3 and higher: the library gives the ion isolated for the last stage; msconvert also the earlier stages and every SPS mass (reader-thermo.md 6)",
    ),
    (
        "precursors.activation",
        "differs",
        lambda a, b, sa, sb, f: f == "Thermo RAW" and a == ["ultraviolet photodissociation"] and b == ["photodissociation"],
        "Thermo UVPD: the file states UV; msconvert writes the general term (reader-thermo.md 3)",
    ),
    (
        "precursors.activation",
        "differs",
        lambda a, b, sa, sb, f: f == "Thermo RAW" and supplemental_twice(a, b),
        "Thermo EThcD and ETciD: msconvert writes the supplemental step as a plain HCD or CID too (reader-thermo.md 3)",
    ),
]


# ---------------------------------------------------------------- CV


class Cv:
    """Names and is_a parents of PSI-MS terms, from psi-ms.obo."""

    def __init__(self, path: Path):
        self.name: dict[str, str] = {}
        self.parents: dict[str, set[str]] = collections.defaultdict(set)
        term = None
        for line in path.read_text(encoding="utf-8").splitlines():
            if line.startswith("[Term]"):
                term = None
            elif line.startswith("id: "):
                term = line[4:].strip()
            elif term and line.startswith("name: "):
                self.name[term] = line[6:].strip()
            elif term and (line.startswith("is_a: ") or line.startswith("relationship: part_of ")):
                if line.startswith("is_a: "):
                    self.parents[term].add(line[6:].split("!")[0].strip())

    def is_a(self, term: str, ancestor: str) -> bool:
        seen, todo = set(), [term]
        while todo:
            t = todo.pop()
            if t == ancestor:
                return True
            if t not in seen:
                seen.add(t)
                todo.extend(self.parents.get(t, ()))
        return False


# ---------------------------------------------------------------- mzML, literally


def params(el, groups) -> list[tuple[str, str, str, str]]:
    """(accession, value, unit accession, name) of the cvParams of `el`, its param groups first."""
    out = []
    for child in el:
        if child.tag == NS + "referenceableParamGroupRef":
            out.extend(groups.get(child.get("ref"), []))
        elif child.tag == NS + "cvParam":
            out.append(
                (child.get("accession"), child.get("value", ""), child.get("unitAccession", ""), child.get("name", ""))
            )
    return out


def user_params(el) -> dict[str, tuple[str, str]]:
    return {u.get("name"): (u.get("value", ""), u.get("unitAccession", "")) for u in el.findall(NS + "userParam")}


def num(p, acc):
    for a, v, _, _ in p:
        if a == acc:
            try:
                return float(v)
            except ValueError:
                return None
    return None


def has(p, acc):
    return any(a == acc for a, *_ in p)


def unit_of(p, acc):
    for a, _, u, _ in p:
        if a == acc:
            return u
    return None


TO_MS = {"UO:0000028": 1.0, "UO:0000010": 1e3, "UO:0000031": 6e4, "": 1.0}


def decode(bda, groups, count, cv: Cv):
    p = params(bda, groups)
    binary = bda.find(NS + "binary")
    raw = base64.b64decode(binary.text or "") if binary is not None else b""
    if has(p, "MS:1000574"):
        raw = zlib.decompress(raw) if raw else raw
    elif not has(p, "MS:1000576"):
        compressions = [a for a, *_ in p if cv.is_a(a, "MS:1000572")]
        if compressions:
            return None, p, f"compression {compressions[0]} not read by this parser"
    dtype = (
        "<f8" if has(p, "MS:1000523") else "<f4" if has(p, "MS:1000521")
        else "<i8" if has(p, "MS:1000522") else "<i4" if has(p, "MS:1000519") else None
    )
    if dtype is None:
        return None, p, "no data type"
    data = np.frombuffer(raw, dtype=dtype).astype(np.float64)
    if count is not None and len(data) != count:
        return data, p, f"array length {len(data)} != defaultArrayLength {count}"
    return data, p, None


def read_mzml(path: Path, cv: Cv, limit: int):
    """The spectra of an mzML, as dicts shaped like the library's serde output."""
    problems = collections.Counter()
    spectra = list(iter_mzml(path, cv, limit, problems))
    return spectra, problems


def iter_mzml(path: Path, cv: Cv, limit: int, problems):
    """The spectra of an mzML one at a time; what it cannot read literally is counted in `problems`."""
    groups: dict[str, list] = {}
    analyzers: dict[str, list[tuple[int, str]]] = {}
    default_ic = None
    n = 0
    for event, el in ET.iterparse(str(path), events=("end", "start")):
        if event == "start":
            if el.tag == NS + "run":
                default_ic = el.get("defaultInstrumentConfigurationRef")
            continue
        tag = el.tag
        if tag == NS + "referenceableParamGroup":
            groups[el.get("id")] = params(el, groups)
        elif tag == NS + "instrumentConfiguration":
            found = []
            for comp in el.iter(NS + "analyzer"):
                terms = [a for a, *_ in params(comp, groups) if cv.is_a(a, "MS:1000443")]
                if terms:
                    found.append((int(comp.get("order", "0")), terms[0]))
            analyzers[el.get("id")] = found
        elif tag == NS + "spectrum":
            s, why = spectrum(el, groups, analyzers, default_ic, cv)
            for w in why:
                problems[w] += 1
            el.clear()
            yield s
            n += 1
            if n >= limit:
                return
        elif tag == NS + "chromatogramList":
            return


def spectrum(el, groups, analyzers, default_ic, cv: Cv):
    why = []
    p = params(el, groups)
    count = int(el.get("defaultArrayLength", "0"))
    scan = el.find(f"{NS}scanList/{NS}scan")
    sp = params(scan, groups) if scan is not None else []
    level = num(p, "MS:1000511")
    out = {
        "index": int(el.get("index", "-1")),
        "native_id": el.get("id", ""),
        "ms_level": None if level is None else int(level),
        "spectrum_type": sorted(cv.name.get(a, a) for a, *_ in p if cv.is_a(a, "MS:1000559") and a != "MS:1000294"),
        "polarity": "positive" if has(p, "MS:1000130") else "negative" if has(p, "MS:1000129") else "unknown",
        "centroided": has(p, "MS:1000127"),
        "tic": num(p, "MS:1000285"),
        "base_peak_mz": num(p, "MS:1000504"),
        "base_peak_intensity": num(p, "MS:1000505"),
    }
    rt = num(sp, "MS:1000016")
    if rt is not None:
        rt *= {"UO:0000031": 60.0, "UO:0000010": 1.0}.get(unit_of(sp, "MS:1000016"), float("nan"))
    out["rt"] = rt
    it = num(sp, "MS:1000927")
    out["injection_time_ms"] = None if it is None else it * TO_MS.get(unit_of(sp, "MS:1000927"), float("nan"))
    out["faims_cv"] = num(sp, "MS:1001581") if num(sp, "MS:1001581") is not None else num(p, "MS:1001581")
    out["filter_string"] = next((v for a, v, *_ in sp + p if a == "MS:1000512"), None)
    mob = mobility(sp)
    out["scan_ion_mobility"] = mob
    window = scan.find(f"{NS}scanWindowList/{NS}scanWindow") if scan is not None else None
    if window is not None:
        wp = params(window, groups)
        lo, hi = num(wp, "MS:1000501"), num(wp, "MS:1000500")
        out["scan_window"] = [lo, hi] if lo is not None and hi is not None else None
    else:
        out["scan_window"] = None
    up = user_params(el)
    lo, hi = up.get("ion mobility lower limit"), up.get("ion mobility upper limit")
    out["ion_mobility_range"] = [float(lo[0]), float(hi[0])] if lo and hi else None
    ic = (scan.get("instrumentConfigurationRef") if scan is not None else None) or default_ic
    found = sorted(analyzers.get(ic, []))
    out["mass_analyzer"] = found[-1][1] if found else None

    arrays = {}
    for bda in el.iter(NS + "binaryDataArray"):
        data, bp, problem = decode(bda, groups, count, cv)
        if problem:
            why.append(problem)
        kinds = [a for a, *_ in bp if cv.is_a(a, "MS:1000513")]
        if not kinds or data is None:
            continue
        kind = kinds[0]
        unit = next((u for a, _, u, _ in bp if a == kind), "")
        arrays[kind] = (data, unit, cv.name.get(kind, kind))
    out["mz"] = arrays.get("MS:1000514", (None,))[0]
    out["intensity"] = arrays.get("MS:1000515", (None,))[0]
    im = [(k, v) for k, v in arrays.items() if "ion mobility" in v[2] or "inverse reduced" in v[2]]
    out["ion_mobility"] = None
    if im:
        k, (data, unit, name) = im[0]
        if "inverse reduced" in name or unit == "MS:1002814":
            out["ion_mobility"] = {"values": data, "unit": "inverse_k0_vs_per_cm2"}
        else:
            out["ion_mobility"] = {"values": data * TO_MS.get(unit, float("nan")), "unit": "drift_time_ms"}
    lower = next((v[0] for v in arrays.values() if v[2] == "scanning quadrupole position lower bound m/z array"), None)
    upper = next((v[0] for v in arrays.values() if v[2] == "scanning quadrupole position upper bound m/z array"), None)
    out["quadrupole_range"] = {"lower": lower, "upper": upper} if lower is not None and upper is not None else None

    precursors = []
    for pre in el.iterfind(f"{NS}precursorList/{NS}precursor"):
        iw = pre.find(NS + "isolationWindow")
        wp = params(iw, groups) if iw is not None else []
        act = pre.find(NS + "activation")
        ap = params(act, groups) if act is not None else []
        base = {
            "isolation_target_mz": num(wp, "MS:1000827"),
            "isolation_lower_offset": num(wp, "MS:1000828"),
            "isolation_upper_offset": num(wp, "MS:1000829"),
            "activation": sorted(cv.name.get(a, a) for a, *_ in ap if cv.is_a(a, "MS:1000044") and a != "MS:1000044"),
            "collision_energy": num(ap, "MS:1000045"),
            "collision_energy_is_normalized": has(ap, "MS:1000138"),
            "spectrum_ref": pre.get("spectrumRef"),
        }
        ions = pre.findall(f"{NS}selectedIonList/{NS}selectedIon")
        if not ions:
            precursors.append({**base, "selected_mz": None, "charge": None, "intensity": None, "ion_mobility": None})
        for ion in ions:
            ip = params(ion, groups)
            charge = num(ip, "MS:1000041")
            precursors.append(
                {
                    **base,
                    "selected_mz": num(ip, "MS:1000744"),
                    "charge": None if charge is None else int(charge),
                    "intensity": num(ip, "MS:1000042"),
                    "ion_mobility": mobility(ip),
                }
            )
    out["precursors"] = precursors
    return out, why


def mobility(p):
    v = num(p, "MS:1002815")
    if v is not None:
        return {"value": v, "unit": "inverse_k0_vs_per_cm2"}
    v = num(p, "MS:1002476")
    if v is not None:
        return {"value": v * TO_MS.get(unit_of(p, "MS:1002476"), float("nan")), "unit": "drift_time_ms"}
    return None


# ---------------------------------------------------------------- the library's side


ANALYZERS = {
    "orbitrap": "MS:1000484", "fticr": "MS:1000079", "tof": "MS:1000084", "astral": "MS:1003379",
    "quadrupole": "MS:1000081", "quadrupole_ion_trap": "MS:1000082",
    "radial_ejection_linear_ion_trap": "MS:1000083", "axial_ejection_linear_ion_trap": "MS:1000078",
    "linear_ion_trap": "MS:1000291", "ion_trap": "MS:1000264", "magnetic_sector": "MS:1000080",
}
SPECTRUM_TYPES = {
    "ms1": "MS1 spectrum", "msn": "MSn spectrum", "sim": "SIM spectrum", "srm": "SRM spectrum",
    "crm": "CRM spectrum", "precursor_ion": "precursor ion spectrum",
    "constant_neutral_loss": "constant neutral loss spectrum",
    "constant_neutral_gain": "constant neutral gain spectrum", "calibration": "calibration spectrum",
    "electromagnetic_radiation": "electromagnetic radiation spectrum",
    "absorption": "absorption spectrum", "emission": "emission spectrum",
}
DISSOCIATIONS = {
    "cid": "collision-induced dissociation", "hcd": "beam-type collision-induced dissociation",
    "etd": "electron transfer dissociation", "ecd": "electron capture dissociation",
    "ead": "electron activated dissociation", "uvpd": "ultraviolet photodissociation",
    "irmpd": "infrared multiphoton dissociation",
    "supplemental_cid": "supplemental collision-induced dissociation",
    "supplemental_hcd": "supplemental beam-type collision-induced dissociation",
}


def enum_name(v, table):
    if v is None:
        return None
    if isinstance(v, str):
        return table.get(v, v)
    if isinstance(v, dict):
        if "other" in v:
            return v["other"]["accession"] if isinstance(v["other"], dict) else v["other"]
        return next(iter(v.values()))
    return str(v)


def library(s: dict) -> dict:
    """A library spectrum in the parser's shape."""
    s = dict(s)
    s["mass_analyzer"] = enum_name(s.get("mass_analyzer"), ANALYZERS)
    t = enum_name(s.get("spectrum_type"), SPECTRUM_TYPES)
    s["spectrum_type"] = t
    s["mz"] = np.asarray(s.get("mz", []), dtype=np.float64)
    s["intensity"] = np.asarray(s.get("intensity", []), dtype=np.float64)
    if s.get("ion_mobility"):
        s["ion_mobility"] = {**s["ion_mobility"], "values": np.asarray(s["ion_mobility"]["values"])}
    if s.get("quadrupole_range"):
        q = s["quadrupole_range"]
        s["quadrupole_range"] = {"lower": np.asarray(q["lower"]), "upper": np.asarray(q["upper"])}
    for p in s.get("precursors", []):
        p["activation"] = sorted(enum_name(a, DISSOCIATIONS) for a in p.get("activation", []))
    return s


# ---------------------------------------------------------------- comparison


def close(a, b, rel=1e-6, abs_=1e-9):
    if a is None or b is None:
        return a is b
    if isinstance(a, float) or isinstance(b, float):
        if math.isnan(a) and math.isnan(b):
            return True
        return abs(a - b) <= abs_ + rel * max(abs(a), abs(b))
    return a == b


def show(v):
    if isinstance(v, np.ndarray):
        head = ", ".join(f"{x:.6g}" for x in v[:3])
        return f"[{len(v)}: {head}{', ...' if len(v) > 3 else ''}]"
    if isinstance(v, dict):
        return "{" + ", ".join(f"{k}: {show(x)}" for k, x in v.items()) + "}"
    if isinstance(v, list):
        return "[" + ", ".join(show(x) for x in v) + "]"
    return repr(v)


def compare_arrays(name, a, b, out):
    a = np.asarray([] if a is None else a, dtype=np.float64)
    b = np.asarray([] if b is None else b, dtype=np.float64)
    if len(a) != len(b):
        out.append((name, "length", a, b))
        return
    if len(a) == 0:
        return
    tol = 1e-9 + 1e-6 * np.maximum(np.abs(a), np.abs(b))
    bad = ~((np.abs(a - b) <= tol) | (np.isnan(a) & np.isnan(b)))
    if bad.any():
        out.append((name, "values", a, b))


def compare(sa: dict, sb: dict) -> list:
    """(field, kind, library value, convert value) for every difference of two spectra."""
    out = []
    for f in ("native_id", "ms_level", "polarity", "centroided", "rt", "tic", "base_peak_mz", "base_peak_intensity",
              "injection_time_ms", "faims_cv", "filter_string", "mass_analyzer"):
        a, b = sa.get(f), sb.get(f)
        if not close(a, b):
            kind = "missing_in_library" if a is None else "missing_in_convert" if b is None else "differs"
            out.append((f, kind, a, b))
    t = sa.get("spectrum_type")
    if t is None and sb["spectrum_type"]:
        out.append(("spectrum_type", "missing_in_library", t, sb["spectrum_type"]))
    elif t is not None and t not in sb["spectrum_type"]:
        out.append(("spectrum_type", "differs", t, sb["spectrum_type"]))
    for f in ("scan_window", "ion_mobility_range"):
        a, b = sa.get(f), sb.get(f)
        if (a is None) != (b is None) or (a is not None and not all(close(x, y) for x, y in zip(a, b))):
            kind = "missing_in_library" if a is None else "missing_in_convert" if b is None else "differs"
            out.append((f, kind, a, b))
    a, b = sa.get("scan_ion_mobility"), sb.get("scan_ion_mobility")
    if (a is None) != (b is None) or (a and (a["unit"] != b["unit"] or not close(a["value"], b["value"]))):
        kind = "missing_in_library" if a is None else "missing_in_convert" if b is None else "differs"
        out.append(("scan_ion_mobility", kind, a, b))
    compare_arrays("mz", sa["mz"], sb["mz"], out)
    compare_arrays("intensity", sa["intensity"], sb["intensity"], out)
    a, b = sa.get("ion_mobility"), sb.get("ion_mobility")
    if (a is None) != (b is None):
        out.append(("ion_mobility", "missing_in_library" if a is None else "missing_in_convert", a, b))
    elif a:
        if a["unit"] != b["unit"]:
            out.append(("ion_mobility.unit", "differs", a["unit"], b["unit"]))
        compare_arrays("ion_mobility", a["values"], b["values"], out)
    a, b = sa.get("quadrupole_range"), sb.get("quadrupole_range")
    if (a is None) != (b is None):
        out.append(("quadrupole_range", "missing_in_library" if a is None else "missing_in_convert", a, b))
    elif a:
        compare_arrays("quadrupole_range.lower", a["lower"], b["lower"], out)
        compare_arrays("quadrupole_range.upper", a["upper"], b["upper"], out)
    pa, pb = sa.get("precursors", []), sb.get("precursors", [])
    if len(pa) != len(pb):
        out.append(("precursors", "count", pa, pb))
    for x, y in zip(pa, pb):
        for f in ("selected_mz", "isolation_target_mz", "isolation_lower_offset", "isolation_upper_offset", "charge",
                  "intensity", "collision_energy", "collision_energy_is_normalized", "spectrum_ref", "activation"):
            a, b = x.get(f), y.get(f)
            if not close(a, b):
                kind = "missing_in_library" if a is None else "missing_in_convert" if b is None else "differs"
                out.append((f"precursors.{f}", kind, a, b))
        a, b = x.get("ion_mobility"), y.get("ion_mobility")
        if (a is None) != (b is None) or (a and not close(a["value"], b["value"])):
            kind = "missing_in_library" if a is None else "missing_in_convert" if b is None else "differs"
            out.append(("precursors.ion_mobility", kind, a, b))
    return out


def near(a, b, rel) -> bool:
    return a is not None and b is not None and abs(a - b) <= rel * max(abs(a), abs(b))


def one_scale_factor(sa, sb) -> bool:
    """msconvert's TIC and base peak intensity are the library's times one factor above 0."""
    try:
        f1 = sb["tic"] / sa["tic"]
        f2 = sb["base_peak_intensity"] / sa["base_peak_intensity"]
    except (KeyError, TypeError, ZeroDivisionError):
        return False
    return f1 > 0 and near(f1, f2, 1e-4)


def drift_bin(s) -> bool:
    m = s.get("scan_ion_mobility")
    return bool(m) and m.get("unit") == "drift_time_ms"


def cut_by_msconvert(a, b) -> bool:
    """Every library m/z equal to msconvert's or up to 0.001 above it."""
    d = np.asarray(a, dtype=np.float64) - np.asarray(b, dtype=np.float64)
    return len(d) > 0 and bool(((d >= -1e-9) & (d <= 0.0011)).all())


def last_stage(p, converted) -> bool:
    """Whether msconvert has the library's one precursor too, with no dissociation the library lacks."""
    return any(close(p["isolation_target_mz"], q["isolation_target_mz"]) and set(q["activation"]) <= set(p["activation"])
               for q in converted)


def supplemental_twice(a, b) -> bool:
    """Whether `b` is `a`, an ETD with a supplemental step, plus the plain term of that step."""
    plain = {"supplemental collision-induced dissociation": "collision-induced dissociation",
             "supplemental beam-type collision-induced dissociation": "beam-type collision-induced dissociation"}
    return "electron transfer dissociation" in a and any(x in plain and sorted([*a, plain[x]]) == sorted(b) for x in a)


def has_etd(s) -> bool:
    return any("electron transfer dissociation" in p.get("activation", []) for p in s.get("precursors", []))


# ---------------------------------------------------------------- the run


# The ion mobility values msconvert writes with a spectrum, its scan, its ions or as an array.
MOBILITY = {
    "MS:1002476": "MS:1002476", "MS:1002477": "MS:1002476", "MS:1003007": "MS:1002476",
    "MS:1003153": "MS:1002476", "MS:1002815": "MS:1002815", "MS:1003006": "MS:1002815",
    "MS:1003008": "MS:1002815", "MS:1001581": "MS:1001581",
}


def run_terms(path: Path, cv: Cv) -> dict:
    """What an mzML says of its instrument and sample, shaped like the library's RunInfo, as accessions."""
    groups: dict[str, list] = {}
    samples, configurations, models, mobility, default = [], [], {}, set(), None
    for event, el in ET.iterparse(str(path), events=("end", "start")):
        if event == "start":
            if el.tag == NS + "run":
                default = el.get("defaultInstrumentConfigurationRef")
            continue
        if el.tag == NS + "referenceableParamGroup":
            groups[el.get("id")] = params(el, groups)
        elif el.tag == NS + "sample":
            # the id attribute is an xml:id: "_x0020_" stands for a space
            samples.append(re.sub("_x([0-9a-fA-F]{4})_", lambda m: chr(int(m.group(1), 16)), el.get("id")))
        elif el.tag == NS + "instrumentConfiguration":
            models[el.get("id")] = next((a for a, *_ in params(el, groups) if cv.is_a(a, "MS:1000031")), None)
            parts = {"ion_source": None, "analyzers": [], "detectors": []}
            for tag, root in (("source", "MS:1000008"), ("analyzer", "MS:1000443"), ("detector", "MS:1000026")):
                for c in sorted(el.iter(NS + tag), key=lambda c: int(c.get("order", "0"))):
                    term = next((a for a, *_ in params(c, groups) if cv.is_a(a, root)), None)
                    if tag == "source":
                        parts["ion_source"] = term
                    elif term:
                        parts[tag + "s"].append(term)
            if any(parts.values()):
                configurations.append(parts)
        elif el.tag == NS + "cvParam" and el.get("accession") in MOBILITY:
            mobility.add(MOBILITY[el.get("accession")])
        elif el.tag == NS + "spectrum":
            el.clear()
        elif el.tag == NS + "chromatogramList":
            break
    return {
        "instrument_model_term": models.get(default) or next(iter(models.values()), None),
        "sample_id": samples[0] if samples else None,
        "instrument_configurations": configurations,
        "ion_mobility_type": min(mobility) if mobility else None,
    }


def library_terms(info: dict) -> dict:
    """The same fields of the library's RunInfo, as accessions."""
    acc = lambda t: t and t["accession"]
    return {
        "instrument_model_term": acc(info["instrument_model_term"]),
        "sample_id": info["sample_id"],
        "instrument_configurations": [
            {"ion_source": acc(c["ion_source"]), "analyzers": [acc(t) for t in c["analyzers"]],
             "detectors": [acc(t) for t in c["detectors"]]}
            for c in info["instrument_configurations"]
        ],
        "ion_mobility_type": acc(info["ion_mobility_type"]),
    }


def compare_run(lib: dict, conv: dict) -> list:
    """(field, kind, library value, convert value) of the run; parts of a configuration one by one."""
    out = []
    for f in ("instrument_model_term", "sample_id", "ion_mobility_type"):
        a, b = lib[f], conv[f]
        if a != b:
            out.append((f"run.{f}", "missing_in_library" if a is None else "missing_in_convert" if b is None else "differs", a, b))
    a, b = lib["instrument_configurations"], conv["instrument_configurations"]
    if len(a) != len(b):
        out.append(("run.instrument_configurations", "count", a, b))
        return out
    for x, y in zip(a, b):
        for f in ("ion_source", "analyzers", "detectors"):
            if x[f] != y[f]:
                kind = "differs" if x[f] and y[f] else "missing_in_convert" if x[f] else "missing_in_library"
                out.append((f"run.{f}", kind, x[f], y[f]))
    return out


# The manufacturers' general instrument terms: they name no model.
GENERAL_MODELS = {
    "MS:1000031", "MS:1000121", "MS:1000122", "MS:1000123", "MS:1000124", "MS:1000125", "MS:1000126",
    "MS:1000483", "MS:1000488", "MS:1000489", "MS:1000490", "MS:1000491", "MS:1000492", "MS:1000493",
    "MS:1000494", "MS:1000495", "MS:1000602", "MS:1000603", "MS:1001800", "MS:1003452", "MS:1003453",
    "MS:1003454", "MS:1003455",
}
# As KNOWN, for the rows of the run; the condition gets (library value, convert value, RunInfo, format).
KNOWN_RUN = [
    ("run.instrument_model_term", "missing_in_library", lambda a, b, i, f: b in GENERAL_MODELS,
     "a manufacturer's general term names no model; None in the library (RunInfo docs)"),
    ("run.instrument_model_term", "differs", lambda a, b, i, f: f == "Bruker BAF" and b == "MS:1001547",
     "msconvert writes the maXis series for impact and compact instruments; the library their own term"),
    ("run.instrument_model_term", "missing_in_library", lambda a, b, i, f: f == "Bruker BAF" and b == "MS:1001547" and "maxis" not in (i["instrument_model"] or "").lower(),
     "msconvert writes the maXis series for an instrument the vocabulary has no term for; None in the library"),
    ("run.ion_source", "missing_in_library", lambda a, b, i, f: b == "MS:1000073" and f.startswith(("SCIEX", "Shimadzu", "Mobilion")),
     "msconvert writes electrospray for every file of this vendor; None in the library (InstrumentConfiguration docs)"),
    ("run.ion_source", "missing_in_library", lambda a, b, i, f: b == "MS:1000073" and f.startswith("Thermo"),
     "Thermo: the scans name no ionization the vocabulary has; msconvert writes electrospray"),
    ("run.ion_source", "differs", lambda a, b, i, f: f == "Agilent MassHunter" and a == "MS:1000073" and b == "MS:1000397",
     "Agilent: msconvert writes microelectrospray for every electrospray source; the library electrospray, as the file states"),
    ("run.ion_source", "differs", lambda a, b, i, f: f == "Agilent MassHunter" and a == "MS:1000073" and b == "MS:1000398",
     "Agilent: msconvert writes nanoelectrospray for a Jet Stream source (IonMode 2048); the library electrospray"),
    ("run.analyzers", "differs", lambda a, b, i, f: f.startswith("Shimadzu") and b == ["MS:1000081", "MS:1000081", "MS:1000084"],
     "msconvert writes the Q-TOF for every Shimadzu file without transitions; the library goes by the data (RunInfo docs)"),
    ("run.detectors", "missing_in_library", lambda a, b, i, f: f.startswith("Shimadzu") and b == ["MS:1000114"],
     "msconvert writes the Q-TOF's detector for a Shimadzu single quadrupole; None in the library"),
    ("run.detectors", "differs", lambda a, b, i, f: f.startswith("Shimadzu") and b == ["MS:1000114"],
     "msconvert writes the Q-TOF's detector for Shimadzu triple quadrupole scans; the library the triple quadrupole's"),
    ("run.instrument_configurations", "count", lambda a, b, i, f: f.startswith("Thermo") and len(a) == len(b) + 1 and {"MS:1000621"} == {d for c in b for d in c["detectors"]},
     "Thermo: of an instrument with an unknown model msconvert writes only the photodiode array detector"),
    ("run.ion_mobility_type", "missing_in_convert", lambda a, b, i, f: a == "MS:1001581",
     "FAIMS is on in a scan past the ones convert was asked for"),
]


def known_run(field, kind, a, b, info, fmt):
    for f, k, cond, reason in KNOWN_RUN:
        if f == field and k == kind and cond(a, b, info, fmt):
            return reason
    return None


# Files only one side reads, known and documented: (part of the path, reason).
KNOWN_FILES = [
    ("MSV000099804/ADH_MS2_IRMPD_19prct.raw", "convert: instrument model not parsed (IRMPD); fixed in 0.1.1 (lead)"),
    ("MSV000099804/PK_nTD_IRMPD_3ms_20prct.raw", "convert: instrument model not parsed (IRMPD); fixed in 0.1.1 (lead)"),
    ("sciex/edited/tofUnknownModel.wiff", "convert refuses an unknown instrument model, as msconvert (an edited file)"),
]


def same_peaks(sa, sb) -> bool:
    """The same (m/z, intensity) pairs, in any order."""
    pairs = lambda s: sorted(zip(np.asarray(s["mz"]).tolist(), np.asarray(s["intensity"]).tolist()))
    return len(sa["mz"]) == len(sb["mz"]) and all(
        close(x[0], y[0]) and close(x[1], y[1]) for x, y in zip(pairs(sa), pairs(sb))
    )


def known(field, kind, a, b, sa, sb, fmt):
    for f, k, cond, reason in KNOWN:
        if f == field and k == kind:
            try:
                if cond(a, b, sa, sb, fmt):
                    return reason
            except (KeyError, TypeError):
                pass
    return None


# ---------------------------------------------------------------- driver


def inputs(data: Path):
    found = []
    for root, dirs, files in os.walk(data):
        if Path(root) == data:
            dirs[:] = [d for d in dirs if d not in SKIP]
        for name in sorted(dirs):
            if name.endswith(SUFFIXES):
                found.append(Path(root) / name)
        dirs[:] = [d for d in dirs if not d.endswith(SUFFIXES)]
        for name in sorted(files):
            if name.endswith(SUFFIXES) and not name.endswith(".mbi.mzML"):
                found.append(Path(root) / name)
    return sorted(found)


def native_ids(path: Path, limit: int) -> list[str]:
    """The native ids of the spectra of an mzML, in order, without decoding them."""
    ids = []
    for _, el in ET.iterparse(str(path), events=("start",)):
        if el.tag == NS + "spectrum":
            ids.append(el.get("id", ""))
            if len(ids) >= limit:
                break
        elif el.tag == NS + "chromatogramList":
            break
    return ids


def last_line(p: subprocess.CompletedProcess) -> str:
    text = [l.strip() for l in (p.stderr + "\n" + p.stdout).splitlines() if l.strip()]
    return " / ".join(text[-3:]) if text else f"exit {p.returncode}"


def run_file(path: Path, args, cv: Cv, rows, files_log):
    """Compare one file, one spectrum pair at a time (a profile spectrum can have a million points).

    Spectra pair by native id, in the order both sides give them: a spectrum only one side has is
    a row of its own and does not shift the pairs after it."""
    t0 = time.time()
    entry = {"file": str(path), "vendor": path.relative_to(args.data).parts[0] if args.data in path.parents else ""}
    files_log.append(entry)
    tmp = Path(tempfile.mkdtemp(prefix="agreement-", dir=args.scratch))
    try:
        # never more than `limit` spectra, also where the library cannot open the file
        cmd = [args.rawbridge, "convert", str(path), "-o", str(tmp), "--mzML", "--filter", f"index [0,{args.limit - 1}]"]
        if path.suffix.lower() in (".wiff", ".wiff2"):
            cmd += ["--runIndexSet", "0"]  # the sample the library reads (sciex.sample = 0)
        conv = subprocess.run(cmd, capture_output=True, text=True, timeout=args.timeout)
        written = sorted(tmp.glob("*.mzML"))
        problems = collections.Counter()
        if conv.returncode != 0 or not written:
            entry["convert_error"] = last_line(conv)
        dump = subprocess.Popen(
            [args.dump, str(path), json.dumps(SETTINGS), str(args.limit)],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )
        head = json.loads(dump.stdout.readline() or "{}")
        entry["format"], entry["library_len"] = head.get("format"), head.get("len")
        if "convert_error" in entry:
            dump.kill()
            dump.wait()
            if not head:
                entry["library_error"] = (dump.stderr.read().strip().splitlines() or ["no output"])[-1:]
            return
        entry["convert_outputs"] = len(written)
        if head.get("info"):
            for field, kind, a, b in compare_run(library_terms(head["info"]), run_terms(written[0], cv)):
                reason = known_run(field, kind, a, b, head["info"], entry["format"])
                rows_add(rows, entry, field, kind, a, b, {}, {}, reason)
        ids = native_ids(written[0], args.limit)
        position = {nid: i for i, nid in reversed(list(enumerate(ids)))}
        converted = iter_mzml(written[0], cv, args.limit, problems)
        cursor = 0  # the next converted spectrum
        lib_n = failed = points = 0
        for line in dump.stdout:
            raw = json.loads(line)
            if "native_id" not in raw and "error" not in raw:
                continue  # the read report
            lib_n += 1
            if "error" in raw:
                failed += 1
                continue
            sa = library(raw)
            points += len(sa["mz"])
            j = position.get(sa["native_id"])
            if j is None:
                if len(ids) == args.limit and cursor >= len(ids):
                    continue  # past the spectra convert was asked for
                kind = f"missing_in_convert ({sa.get('spectrum_type') or 'no type'} MS{sa.get('ms_level')})"
                reason = known("spectrum", kind, sa["native_id"], None, sa, {}, entry["format"])
                rows_add(rows, entry, "spectrum", kind, sa["native_id"], None, sa, {}, reason)
                continue
            if j < cursor:
                rows_add(rows, entry, "spectrum", "order differs", sa["native_id"], ids[j], sa, {}, None)
                continue
            while cursor < j:
                skipped = next(converted)
                rows_add(rows, entry, "spectrum", "missing_in_library", None, skipped["native_id"], skipped, skipped, None)
                cursor += 1
            sb = next(converted)
            cursor += 1
            for field, kind, a, b in compare(sa, sb):
                reason = known(field, kind, a, b, sa, sb, entry["format"])
                rows_add(rows, entry, field, kind, a, b, sa, sb, reason)
            if points > args.max_points or time.time() - t0 > args.timeout:
                entry["stopped"] = f"after {lib_n} spectra ({points} points)"
                dump.kill()
                break
        else:
            # what convert has past the library's last spectrum, where the library gave all of its own
            if entry["library_len"] is not None and entry["library_len"] <= args.limit:
                for skipped in converted:
                    rows_add(rows, entry, "spectrum", "missing_in_library", None, skipped["native_id"], skipped, skipped, None)
        dump.wait(timeout=120)
        err = dump.stderr.read()
        if dump.returncode != 0 and "stopped" not in entry:
            entry["library_error"] = err.strip().splitlines()[-1:] or ["exit %d" % dump.returncode]
        entry["parser_problems"] = dict(problems)
        entry.update(library_read=lib_n, convert_read=len(ids), library_failed=failed)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)
        entry["seconds"] = round(time.time() - t0, 1)


# Known differences between the library and a vendor's native reader: (field, kind, condition,
# reason), the condition as in KNOWN plus the reader's type name.
def same_nonzero(sa, sn) -> bool:
    """The same (m/z, intensity) points once the points of intensity 0 are left out."""
    def nz(mz, i):
        mz, i = np.asarray(mz, dtype=np.float64), np.asarray(i, dtype=np.float64)
        return mz[i != 0], i[i != 0]
    (am, ai), (bm, bi) = nz(sa["mz"], sa["intensity"]), nz(sn.get("mz", []), sn.get("intensity", []))
    return len(am) == len(bm) and bool(np.allclose(am, bm, rtol=1e-6) and np.allclose(ai, bi, rtol=1e-6))


def native_bin(sa) -> bool:
    return drift_bin(sa)


KNOWN_NATIVE = [
    # The lead's verdicts on the native rows of 810cedfc (2026-12-29).
    ("mz", "length", lambda a, b, sa, sn, r: same_nonzero(sa, sn),
     "the same points apart from points of intensity 0: edge zeros (SCIEX), zero padding of drift bins (Waters), the extra point (Agilent), as convert"),
    ("intensity", "length", lambda a, b, sa, sn, r: same_nonzero(sa, sn),
     "the same points apart from points of intensity 0, as convert"),
    ("precursors.collision_energy", "differs", lambda a, b, sa, sn, r: r == "SciexDataset" and close(a, -b),
     "SCIEX: the native reader keeps the stored sign of the collision energy; the library gives its size"),
    ("precursors.collision_energy", "missing_in_library", lambda a, b, sa, sn, r: r == "SciexDataset",
     "SCIEX: an energy the native reader gives on a scan where the library has none (MTBLS143); 0.1.1 (lead)"),
    ("precursors", "count", lambda a, b, sa, sn, r: r == "SciexDataset" and not a and all(set(p) <= {"collision_energy"} for p in b),
     "SCIEX: the native reader gives a collision energy on a scan with no precursor; the library no precursor"),
    ("spectrum", "missing_in_native", lambda a, b, sa, sn, r: r == "SciexDataset",
     "SCIEX: SciexDataset does not decode enhanced resolution scans (type 12) and says so in its notes; 0.1.1 (lead)"),
    ("spectrum", "missing_in_native", lambda a, b, sa, sn, r: r == "WatersRawDataset" and sa.get("ms_level") == 0,
     "Waters: the native reader has no UV functions; the library reads them"),
    ("tic", "missing_in_library", lambda a, b, sa, sn, r: r == "WatersRawDataset" and native_bin(sa),
     "Waters drift bin: the library has no TIC (the whole scan's is not the bin's); the native reader sums the bin"),
    ("base_peak_mz", "missing_in_library", lambda a, b, sa, sn, r: r == "WatersRawDataset" and native_bin(sa),
     "Waters drift bin: no base peak in the library; the native reader takes the bin's"),
    ("base_peak_intensity", "missing_in_library", lambda a, b, sa, sn, r: r == "WatersRawDataset" and native_bin(sa),
     "Waters drift bin: no base peak in the library; the native reader takes the bin's"),
    ("base_peak_mz", "differs", lambda a, b, sa, sn, r: r == "WatersRawDataset",
     "Waters: the stated base peak leaves out the lock mass, as MassLynx; the native reader takes the peaks' (documented)"),
    ("base_peak_intensity", "differs", lambda a, b, sa, sn, r: r == "WatersRawDataset",
     "Waters: the stated base peak leaves out the lock mass, as MassLynx; the native reader takes the peaks' (documented)"),
    ("tic", "differs", lambda a, b, sa, sn, r: r == "WatersRawDataset" and near(a, b, 1e-5),
     "Waters: the stored TIC against the native sum of the peaks (8e-6)"),
    ("precursors.selected_mz", "missing_in_library", lambda a, b, sa, sn, r: r == "WatersRawDataset",
     "Waters all-ion fragmentation: a placeholder selected m/z is None in the library (Precursor::selected_mz docs)"),
    ("tic", "differs", lambda a, b, sa, sn, r: r == "AgilentDataset" and near(a, b, 5e-6),
     "Agilent: msconvert's 6-digit text of the TIC on scans with factor 1 (1e-6); 0.1.1 (lead)"),
    ("base_peak_intensity", "differs", lambda a, b, sa, sn, r: r == "AgilentDataset" and near(a, b, 5e-6),
     "Agilent: msconvert's 6-digit text of the base peak intensity (1e-6); 0.1.1 (lead)"),
    ("precursors.selected_mz", "differs", lambda a, b, sa, sn, r: r == "AgilentDataset" and near(a, b, 1e-4),
     "Agilent Q-TOF: msconvert's group mean of the precursor m/z (reader-agilent.md)"),
    ("scan_window", "differs", lambda a, b, sa, sn, r: r == "AgilentDataset",
     "Agilent: the library's scan window is msconvert's (from the data), the native reader's the method's"),
    (
        "spectrum",
        "missing_in_library",
        lambda a, b, sa, sn, r: r == "AgilentDataset" and not sn.get("mz"),
        "Agilent: an empty drift scan is left out by the library, as msconvert does (MSV000103159; lead, 2026-12-29)",
    ),
    (
        "precursors.collision_energy",
        "differs",
        lambda a, b, sa, sn, r: r == "BafDataset" and close(a, -b),
        "BAF: the native reader keeps the stored sign of the collision energy (negative mode); the library gives its size (lead, 2026-12-29)",
    ),
]


def compare_native(sa: dict, sn: dict) -> list:
    """(field, kind, library value, native value) for the fields the native reader gives."""
    out = []
    for f in ("ms_level", "polarity", "centroided", "rt", "tic", "base_peak_mz", "base_peak_intensity",
              "injection_time_ms"):
        if f in sn and not close(sa.get(f), sn[f]):
            a, b = sa.get(f), sn[f]
            kind = "missing_in_library" if a is None else "missing_in_native" if b is None else "differs"
            out.append((f, kind, a, b))
    for f in ("scan_window",):
        if f in sn:
            a, b = sa.get(f), sn[f]
            if (a is None) != (b is None) or (a is not None and not all(close(x, y) for x, y in zip(a, b))):
                kind = "missing_in_library" if a is None else "missing_in_native" if b is None else "differs"
                out.append((f, kind, a, b))
    if "scan_ion_mobility" in sn:
        a, b = sa.get("scan_ion_mobility"), sn["scan_ion_mobility"]
        if (a is None) != (b is None) or (a and (a["unit"] != b["unit"] or not close(a["value"], b["value"]))):
            kind = "missing_in_library" if a is None else "missing_in_native" if b is None else "differs"
            out.append(("scan_ion_mobility", kind, a, b))
    if "mz" in sn:
        compare_arrays("mz", sa["mz"], np.asarray(sn["mz"], dtype=np.float64), out)
    if "intensity" in sn:
        compare_arrays("intensity", sa["intensity"], np.asarray(sn["intensity"], dtype=np.float64), out)
    if "ion_mobility" in sn:
        a, b = sa.get("ion_mobility"), sn["ion_mobility"]
        if (a is None) != (b is None):
            out.append(("ion_mobility", "missing_in_library" if a is None else "missing_in_native", a, b))
        elif a:
            compare_arrays("ion_mobility", a["values"], np.asarray(b["values"]), out)
    if "precursors" in sn:
        pa, pn = sa.get("precursors", []), sn["precursors"]
        if len(pa) != len(pn):
            out.append(("precursors", "count", pa, pn))
        for x, y in zip(pa, pn):
            for f, b in y.items():
                a = x.get(f)
                if not close(a, b):
                    kind = "missing_in_library" if a is None else "missing_in_native" if b is None else "differs"
                    out.append((f"precursors.{f}", kind, a, b))
    return out


ID = re.compile(r'"native_id":"((?:[^"\\]|\\.)*)"')


def run_native(path: Path, args, rows, files_log):
    """The library against the vendor's native reader (example native_dump), paired by native id."""
    t0 = time.time()
    entry = {"file": str(path), "vendor": path.relative_to(args.data).parts[0] if args.data in path.parents else ""}
    files_log.append(entry)
    cmd = [args.native, str(path), str(args.limit)]
    if path.suffix.lower() == ".d" and (path / "AcqData").is_dir():
        # Agilent: empty drift scans the library leaves out come between its spectra
        cmd = [args.native, str(path), str(args.limit * 200)]
    first = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    head = json.loads(first.stdout.readline() or "{}")
    entry["reader"], entry["native_len"] = head.get("reader"), head.get("len")
    entry["granularity"] = head.get("granularity")
    if not entry["reader"]:
        first.kill()
        first.wait()
        entry["skipped"] = "no native reader"
        return
    ids = []
    for line in first.stdout:
        m = ID.search(line, max(0, line.rfind("\"native_id\":") - 1))
        ids.append(json.loads(f'"{m.group(1)}"') if m else None)
    first.wait()
    if entry["reader"] in UNORDERED:
        return run_native_unordered(path, args, rows, entry, t0)
    position = {nid: i for i, nid in reversed(list(enumerate(ids))) if nid is not None}
    scaling = tdf_scaling(path) if entry["reader"] == "TdfReader" else None
    entry["tdf_scaled"] = scaling is not None
    native = subprocess.Popen(cmd, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    native.stdout.readline()
    lib = subprocess.Popen([args.dump, str(path), json.dumps(SETTINGS), str(args.limit)],
                           stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
    lhead = json.loads(lib.stdout.readline() or "{}")
    entry["format"], entry["library_len"] = lhead.get("format"), lhead.get("len")
    cursor = lib_n = paired = points = 0
    try:
        for line in lib.stdout:
            raw = json.loads(line)
            if "native_id" not in raw:
                continue
            lib_n += 1
            if "error" in raw:
                continue
            sa = library(raw)
            points += len(sa["mz"])
            j = position.get(sa["native_id"])
            if j is None:
                if len(ids) == args.limit and cursor >= len(ids):
                    continue
                rows_add(rows, entry, "spectrum", "missing_in_native", sa["native_id"], None, sa, {}, None)
                continue
            if j < cursor:
                rows_add(rows, entry, "spectrum", "order differs", sa["native_id"], ids[j], sa, {}, None)
                continue
            while cursor < j:
                skipped = json.loads(native.stdout.readline())
                if "error" in skipped:
                    rows_add(rows, entry, "spectrum", "native error", None, skipped["error"], skipped, skipped, None)
                else:
                    reason = native_reason("spectrum", "missing_in_library", None, skipped.get("native_id"), skipped, skipped, entry["reader"])
                    rows_add(rows, entry, "spectrum", "missing_in_library", None, skipped.get("native_id"), skipped, skipped, reason)
                cursor += 1
            sn = scale_native(json.loads(native.stdout.readline()), scaling)
            cursor += 1
            if "error" in sn:
                rows_add(rows, entry, "spectrum", "native error", sa["native_id"], sn["error"], sa, sn, None)
                continue
            paired += 1
            for field, kind, a, b in compare_native(sa, sn):
                reason = None
                for f, k, cond, why in KNOWN_NATIVE:
                    if f == field and k == kind:
                        try:
                            if cond(a, b, sa, sn, entry["reader"]):
                                reason = why
                        except (KeyError, TypeError):
                            pass
                rows_add(rows, entry, field, kind, a, b, sa, sn, reason)
            if points > args.max_points or time.time() - t0 > args.timeout:
                entry["stopped"] = f"after {lib_n} spectra ({points} points)"
                break
    finally:
        for p in (lib, native):
            p.kill()
            p.wait()
        entry.update(library_read=lib_n, native_read=len(ids), paired=paired)
        entry["seconds"] = round(time.time() - t0, 1)


def tdf_scaling(path: Path):
    """{frame id: 100 / AccumulationTime} where the library normalizes timsTOF counts to 100 ms
    (Zstandard TDF, compression type 2 with schema 3: reader-bruker.md, tims.rs intensity_rule);
    None where it keeps raw counts. Read from analysis.tdf itself."""
    import sqlite3
    db = path / "analysis.tdf"
    if not db.exists():
        return None
    con = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
    try:
        meta = dict(con.execute("SELECT Key, Value FROM GlobalMetadata"))
        compression = int(meta.get("TimsCompressionType", 0) or 0)
        major = int(meta.get("SchemaVersionMajor", 0) or 0)
        if (compression, major) != (2, 3):
            return None
        return {int(i): 100.0 / t for i, t in con.execute("SELECT Id, AccumulationTime FROM Frames") if t}
    finally:
        con.close()


def scale_native(sn: dict, scaling) -> dict:
    """The native timsTOF counts as the library gives them: round(count * 100 / accumulation)."""
    if not scaling or "intensity" not in sn:
        return sn
    m = re.match(r"frame=(\d+) ", sn.get("native_id", ""))
    factor = scaling.get(int(m.group(1))) if m else None
    if factor is None:
        return sn
    return {**sn, "intensity": [round(v * factor) for v in sn["intensity"]]}


# Native readers whose spectra come in another order than the library's (SCIEX: by experiment, the
# library by time): the library's first `limit` ids are looked up in the whole native output.
UNORDERED = {"SciexDataset"}


def native_reason(field, kind, a, b, sa, sn, reader):
    for f, k, cond, why in KNOWN_NATIVE:
        if f == field and k == kind:
            try:
                if cond(a, b, sa, sn, reader):
                    return why
            except (KeyError, TypeError):
                pass
    return None


def run_native_unordered(path: Path, args, rows, entry, t0):
    lib = subprocess.run([args.dump, str(path), json.dumps(SETTINGS), str(args.limit)],
                         capture_output=True, text=True, timeout=args.timeout)
    out = lib.stdout.splitlines()
    head = json.loads(out[0]) if out else {}
    entry["format"], entry["library_len"] = head.get("format"), head.get("len")
    lines = [json.loads(l) for l in out[1:]]
    library_spectra = {d["native_id"]: d for d in lines if "native_id" in d and "error" not in d}
    found = {}
    native = subprocess.Popen([args.native, str(path), "1000000000"], stdout=subprocess.PIPE,
                              stderr=subprocess.DEVNULL, text=True)
    native.stdout.readline()
    try:
        for line in native.stdout:
            m = ID.search(line, max(0, line.rfind("\"native_id\":") - 1))
            nid = json.loads(f'"{m.group(1)}"') if m else None
            if nid in library_spectra and nid not in found:
                found[nid] = json.loads(line)
                if len(found) == len(library_spectra):
                    break
            if time.time() - t0 > args.timeout:
                entry["stopped"] = f"native output read for {args.timeout} s"
                break
    finally:
        native.kill()
        native.wait()
    for nid, raw in library_spectra.items():
        sa = library(raw)
        sn = found.get(nid)
        if sn is None:
            rows_add(rows, entry, "spectrum", "missing_in_native", nid, None, sa, {}, None)
            continue
        if "error" in sn:
            rows_add(rows, entry, "spectrum", "native error", nid, sn["error"], sa, sn, None)
            continue
        for field, kind, a, b in compare_native(sa, sn):
            rows_add(rows, entry, field, kind, a, b, sa, sn,
                     native_reason(field, kind, a, b, sa, sn, entry["reader"]))
    entry.update(library_read=len(lines), paired=len(found), seconds=round(time.time() - t0, 1))


def rows_add(rows, entry, field, kind, a, b, sa, sb, reason):
    key = (field, kind, reason or "")
    r = rows.setdefault(key, {"spectra": 0, "files": set(), "vendors": set(), "example": None})
    r["spectra"] += 1
    r["files"].add(entry["file"])
    r["vendors"].add(entry.get("vendor") or "?")
    if r["example"] is None:
        nid = (sa or {}).get("native_id", "")
        other = "native" if entry.get("reader") else "convert"
        r["example"] = f"{entry['file']} | {nid} | library {show(a)} | {other} {show(b)}"


def table(rows, files_log, args) -> str:
    other = "the native reader of each vendor crate (`native_dump`)" if getattr(args, "native", None) else "`rawbridge convert`"
    out = [f"# Agreement test: library (`Run`) against {other}", ""]
    out.append(f"rawbridge {args.commit}, {len(files_log)} files, first {args.limit} spectra of each. "
               f"Library settings: `{json.dumps(SETTINGS)}` (msconvert's defaults). One row per kind of difference; "
               "spectra = spectrum pairs with it (files, for the `run.` fields).")
    out.append("")
    for title, want_known in (("New (not in the known list)", False), ("Known and documented", True)):
        out += [f"## {title}", "", "| Field | Kind | Spectra | Files | Vendors | Example (file, native id, values) |",
                "|---|---|---|---|---|---|"]
        items = sorted(((k, v) for k, v in rows.items() if bool(k[2]) == want_known), key=lambda kv: -kv[1]["spectra"])
        for (field, kind, reason), r in items:
            example = r["example"].replace("|", "/").replace(str(args.data) + "/", "")
            if reason:
                example += f" ({reason})"
            out.append(f"| {field} | {kind} | {r['spectra']} | {len(r['files'])} | {', '.join(sorted(r['vendors']))} | {example} |")
        out.append("")
    stopped = [f for f in files_log if f.get("stopped")]
    if stopped:
        out += ["## Files compared in part (point or time limit)", ""]
        out += [f"- {f['file'].replace(str(args.data) + '/', '')}: {f['stopped']}" for f in stopped]
        out.append("")
    both = [f for f in files_log if f.get("library_error") and f.get("convert_error")]
    errors = [f for f in files_log if bool(f.get("library_error")) != bool(f.get("convert_error"))]
    out += ["## Files only one side could read", "", "| File | Library error | Convert error |", "|---|---|---|"]
    for f in errors:
        why = next((r for part, r in KNOWN_FILES if part in f["file"]), "")
        if why:
            f = {**f, "convert_error": f"(known: {why}) " + f.get("convert_error", "")}
        lib = "; ".join(f.get("library_error", [])) if f.get("library_error") else ""
        out.append(f"| {f['file'].replace(str(args.data) + '/', '')} | {lib[:200]} | {f.get('convert_error', '')[:200]} |")
    out.append("")
    if both:
        out += [f"Both sides refuse {len(both)} files (damaged or not a run): "
                + ", ".join(f["file"].replace(str(args.data) + "/", "") for f in both[:8])
                + (" ..." if len(both) > 8 else ""), ""]
    probs = collections.Counter()
    for f in files_log:
        probs.update(f.get("parser_problems", {}))
    if probs:
        out += ["## mzML the parser could not take literally", ""]
        out += [f"- {k}: {v} spectra" for k, v in probs.most_common()]
    return "\n".join(out) + "\n"


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("files", nargs="*", type=Path)
    ap.add_argument("--data", type=Path, default=Path.home() / "Data/public/rawbridge")
    ap.add_argument("--dump", required=True, help="the agreement_dump example binary")
    ap.add_argument("--rawbridge", help="the rawbridge binary (library against convert)")
    ap.add_argument("--native", help="the native_dump example binary (library against the native reader)")
    ap.add_argument("--out", type=Path, required=True)
    ap.add_argument("--limit", type=int, default=300)
    ap.add_argument("--timeout", type=int, default=1800)
    ap.add_argument("--max-points", type=int, default=30_000_000, help="stop a file after this many library peaks")
    ap.add_argument("--scratch", type=Path, default=None)
    ap.add_argument("--commit", default="?")
    ap.add_argument("--obo", type=Path,
                    default=Path.home() / ".cache/msconvert-rs/pwiz/pwiz/data/common/psi-ms.obo")
    ap.add_argument("--max-bytes", type=float, default=float("inf"), help="skip inputs larger than this")
    ap.add_argument("--vendor", action="append", help="only inputs under this top folder of --data")
    ap.add_argument("--merge", type=Path, nargs="+", help="write one table from the out folders of earlier runs")
    args = ap.parse_args()
    args.data = args.data.resolve()
    args.out.mkdir(parents=True, exist_ok=True)
    if args.merge:
        rows, log = {}, []
        for d in args.merge:
            for r in json.loads((d / "rows.json").read_text()):
                key = (r["field"], r["kind"], r["reason"])
                m = rows.setdefault(key, {"spectra": 0, "files": set(), "vendors": set(), "example": None})
                m["spectra"] += r["spectra"]
                m["files"].update(r["files"])
                m["vendors"].update(r["vendors"])
                m["example"] = m["example"] or r["example"]
            log += json.loads((d / "files.json").read_text())
        (args.out / "table.md").write_text(table(rows, log, args))
        print(args.out / "table.md")
        return finish(rows, log)
    cv = Cv(args.obo)
    files = [f.resolve() for f in args.files] or inputs(args.data)
    if args.vendor:
        files = [f for f in files if f.relative_to(args.data).parts[0] in args.vendor]
    rows, log = {}, []
    for n, f in enumerate(files, 1):
        size = sum(p.stat().st_size for p in f.rglob("*") if p.is_file()) if f.is_dir() else f.stat().st_size
        if size > args.max_bytes:
            log.append({"file": str(f), "skipped": f"{size / 1e9:.1f} GB"})
            continue
        try:
            if args.native:
                run_native(f, args, rows, log)
            else:
                run_file(f, args, cv, rows, log)
        except subprocess.TimeoutExpired:
            log[-1]["convert_error"] = "timeout"
        except Exception as e:  # one bad file does not stop the census
            log[-1]["library_error"] = [f"agreement.py: {type(e).__name__}: {e}"]
        print(f"[{n}/{len(files)}] {f.name}: {log[-1].get('seconds', '-')} s", file=sys.stderr, flush=True)
        (args.out / "files.json").write_text(json.dumps(log, indent=1))
        save_rows(rows, args.out)
    save_rows(rows, args.out)
    (args.out / "table.md").write_text(table(rows, log, args))
    print(args.out / "table.md")
    return finish(rows, log)


def finish(rows, log) -> int:
    """1 when a row is not in the documented list, or only one side can read a file."""
    new = sum(1 for (_, _, reason) in rows if not reason)
    one_side = sum(1 for f in log if bool(f.get("library_error")) != bool(f.get("convert_error"))
                   and not any(part in f["file"] for part, _ in KNOWN_FILES))
    print(f"{new} kinds of difference not in the documented list; {one_side} files only one side reads",
          file=sys.stderr)
    return 1 if new or one_side else 0


def save_rows(rows, out: Path):
    data = [
        {"field": f, "kind": k, "reason": r, "spectra": v["spectra"], "files": sorted(v["files"]),
         "vendors": sorted(v["vendors"]), "example": v["example"]}
        for (f, k, r), v in rows.items()
    ]
    (out / "rows.json").write_text(json.dumps(data, indent=1))


if __name__ == "__main__":
    sys.exit(main())
