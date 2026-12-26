#!/usr/bin/env python3
"""Edited copies of Agilent runs, for states of which only large public files (or none) exist.

Used by crates/rawbridge/tests/agilent_public_data.rs. Each copy is converted by msconvert for its
reference.

usage: agilent_edited_copies.py KIND RUN.d COPY.d

one-segment      MTBLS12618 N3.D: without its second time segment, which has no scans
two-ions         reserpine-MS2sim-010.d: every second SIM scan at m/z 500.1 instead of 609.3
fixed-energy     ImsSynthAllIons.d: high-energy frames at a fixed 30 eV, not a ramp (as MSV000099489)
fixed-energy-25  the same, with 25 eV in the frame records only
fixed-energy-0   the same, with 0 in the frame records
low-mz           ImsSynthAllIons.d: calibrated so that its flight-time grid starts at m/z 4.84 (as
                 MSV000099489, whose grid starts at 0)
no-points        PXD007772 160915KatESPsample11.d: every tenth MS/MS scan loses its point list but
                 keeps its total ion current (as MTBLS6933)
empty-blocks     MTBLS1334 STD_neg_MSMS_1min0069.d: every tenth scan has an empty profile and an empty
                 centroid block, and no total ion current (as PXD001157); by turns
                 with the centroid block first and with -1 as the profile block's offset
"""

import re
import shutil
import struct
import sys
from pathlib import Path


def edit_text(path: Path, pattern: str, new: str) -> None:
    text = path.read_bytes().decode("utf-8")
    text, n = re.subn(pattern, new, text, flags=re.S)
    assert n, f"{path.name}: nothing to edit"
    path.write_bytes(text.encode("utf-8"))


def records(data: bytes, size: int, start: int) -> range:
    return range(start, len(data) - size + 1, size)


def two_ions(acq: Path) -> None:
    scans = bytearray((acq / "MSScan.bin").read_bytes())
    points = bytearray((acq / "MSPeak.bin").read_bytes())
    start = struct.unpack_from("<i", scans, 0x58)[0]
    single = struct.unpack("<f", struct.pack("<f", 500.1))[0]
    for at in list(records(scans, 184, start))[1::2]:
        for field in (36, 84, 100, 108, 168, 176):
            stored = struct.unpack_from("<d", scans, at + field)[0]
            new = 500.09375 if stored == 609.296875 else single
            struct.pack_into("<d", scans, at + field, new)
        struct.pack_into("<i", scans, at + 4, 2)
        struct.pack_into("<f", points, struct.unpack_from("<q", scans, at + 136)[0], 500.09375)
    (acq / "MSScan.bin").write_bytes(scans)
    (acq / "MSPeak.bin").write_bytes(points)


def fixed_energy(acq: Path, of_frame: float) -> None:
    method = acq / "IMSFrameMeth.xml"
    edit_text(
        method,
        r"<FragEnergy>0</FragEnergy>(\s*)<FragEnergyMode>2</FragEnergyMode>\s*"
        r"<FragEnergySegments>.*?</FragEnergySegments>",
        r"<FragEnergy>30</FragEnergy>\1<FragEnergyMode>1</FragEnergyMode>",
    )
    frames = bytearray((acq / "IMSFrame.bin").read_bytes())
    start = struct.unpack_from("<i", frames, 0x48)[0]
    schema = (acq / "IMSFrame.xsd").read_text(encoding="utf-8")
    sizes = {"short": 2, "int": 4, "float": 4, "long": 8, "double": 8}
    types = re.findall(r'element name="\w+" type="xs:(\w+)"', schema)
    high = 0
    for at in records(frames, sum(sizes[t] for t in types), start):
        if struct.unpack_from("<h", frames, at + 18)[0] == 2:  # FragClass; FragEnergy follows
            struct.pack_into("<f", frames, at + 20, of_frame)
            high += 1
    assert high, "no high-energy frames"
    (acq / "IMSFrame.bin").write_bytes(frames)


def no_points(acq: Path, both_blocks: bool) -> None:
    scans = bytearray((acq / "MSScan.bin").read_bytes())
    start = struct.unpack_from("<i", scans, 0x58)[0]
    schema = (acq / "MSScan.xsd").read_text(encoding="utf-8")
    schema = re.sub(r"<!--.*?-->", "", schema, flags=re.S)
    sizes = {"int": 4, "short": 2, "double": 8, "float": 4, "long": 8, "byte": 1}
    types = {
        m[1]: re.findall(r'<xs:element name="([^"]+)" type="([^"]+)"', m[2])
        for m in re.finditer(
            r'<xs:complexType name="([^"]+)">(.*?)</xs:complexType>', schema, re.S
        )
    }
    offsets: dict[str, int] = {}

    def walk(name: str, at: int) -> int:
        for field, kind in types[name]:
            if kind.startswith("xs:"):
                offsets[field] = at
                # declared a double, stored as a float
                at += 4 if field == "ChromScaleFactor" else sizes[kind[3:]]
            else:
                at = walk(kind, at)
        return at

    size = walk("ScanRecordType", 0)
    block = size - offsets["SpectrumFormatID"]
    if both_blocks:
        size += block
        chosen = list(records(scans, size, start))[::10]
    else:
        chosen = [
            at
            for at in records(scans, size, start)
            if struct.unpack_from("<i", scans, at + offsets["MSLevel"])[0] == 2
        ][::10]
    for k, at in enumerate(chosen):
        if both_blocks:
            for field in ("TIC", "BasePeakMZ", "BasePeakValue"):
                struct.pack_into("<d", scans, at + offsets[field], 0.0)
        for shift in (0, block) if both_blocks else (0,):
            struct.pack_into("<q", scans, at + shift + offsets["SpectrumOffset"], 0)
            for field in ("ByteCount", "PointCount", "UncompressedByteCount"):
                struct.pack_into("<i", scans, at + shift + offsets[field], 0)
        if both_blocks and k % 4 > 1:
            struct.pack_into("<q", scans, at + offsets["SpectrumOffset"], -1)
        if both_blocks and k % 2:
            first = at + offsets["SpectrumFormatID"]
            blocks = scans[first : first + 2 * block]
            scans[first : first + 2 * block] = blocks[block:] + blocks[:block]
    (acq / "MSScan.bin").write_bytes(scans)


def main() -> None:
    kind, source, copy = sys.argv[1:4]
    shutil.copytree(source, copy)
    acq = Path(copy) / "AcqData"
    if kind == "one-segment":
        edit_text(acq / "MSTS.xml", r'\s*<TimeSegment TimeSegmentID="2">.*?</TimeSegment>', "")
    elif kind == "two-ions":
        two_ions(acq)
    elif kind.startswith("fixed-energy"):
        fixed_energy(acq, float(kind.removeprefix("fixed-energy").removeprefix("-") or 30))
    elif kind == "low-mz":
        text = (acq / "DefaultMassCal.xml").read_text(encoding="utf-8")
        for a in set(re.findall(r'<Value Number="1">(0\.000\d+)<', text)):
            edit_text(acq / "DefaultMassCal.xml", re.escape(a), repr(float(a) * 0.22))
    elif kind == "no-points":
        no_points(acq, both_blocks=False)
    elif kind == "empty-blocks":
        no_points(acq, both_blocks=True)
    else:
        sys.exit(f"unknown kind {kind}")


main()
