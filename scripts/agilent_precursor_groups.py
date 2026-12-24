#!/usr/bin/env python3
"""Copy an Agilent Q-TOF DDA run and give its MS/MS scans chosen precursor m/z (MSScan.bin MzOfInterest).

Shows how MHDAC groups neighbouring precursors: groups of 2 to 5 values at chosen distances (ppm above
the lowest), in several scan orders, and pairs within three last bits of the 10 ppm limit. The remaining
MS/MS scans get values far apart. Used for the precursor_groups case of
crates/rawbridge/tests/agilent_public_data.rs, made from PXD007772 160915KatESPsample11.d.

usage: agilent_precursor_groups.py RUN.d COPY.d
"""

import itertools
import math
import random
import shutil
import struct
import sys
from pathlib import Path

RECORD, MS_LEVEL, MZ_OF_INTEREST = 220, 20, 84  # layout 6 with one spectrum block


def groups() -> list[list[float]]:
    out, mz = [], 300.0
    pairs = [9.0, 9.9, 9.979, 9.999, 9.999999, 10.000001, 10.001, 10.056, 10.1, 11.0]
    chains = [[0, 9, 18], [0, 9, 14.4], [0, 6, 12.9], [0, 5, 10, 15], [0, 8, 16, 24, 32]]
    for ppm in [[0, p] for p in pairs] + chains:
        for order in list(itertools.permutations(ppm))[:6]:
            out.append([mz * (1 + p * 1e-6) for p in order])
            mz *= 1.003
    rng = random.Random(11)
    for _ in range(200):
        mz *= 1.006
        upper = mz * (1 + 1e-5)
        steps = rng.randint(-3, 3)
        for _ in range(abs(steps)):
            upper = math.nextafter(upper, math.inf if steps > 0 else 0.0)
        out.append([mz, upper])
    return out


def main() -> None:
    source, copy = sys.argv[1:3]
    shutil.copytree(source, copy)
    path = Path(copy) / "AcqData" / "MSScan.bin"
    data = bytearray(path.read_bytes())
    first = struct.unpack_from("<i", data, 0x58)[0]
    records = range(first, len(data), RECORD)
    msms = [r for r in records if struct.unpack_from("<i", data, r + MS_LEVEL)[0] == 2]
    chosen = groups()
    # the groups are interleaved in time; the values of a group keep their order
    turns = [i for i, g in enumerate(chosen) for _ in g]
    random.Random(3).shuffle(turns)
    values = [iter(g) for g in chosen]
    mz = [next(values[i]) for i in turns]
    assert len(mz) <= len(msms), (len(mz), len(msms))
    mz += [max(mz) * 1.0005 ** (k + 1) for k in range(len(msms) - len(mz))]
    for record, value in zip(msms, mz):
        struct.pack_into("<d", data, record + MZ_OF_INTEREST, value)
    path.write_bytes(data)


if __name__ == "__main__":
    main()
