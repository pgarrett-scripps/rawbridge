#!/usr/bin/env python3
"""Copy an Agilent .d and give the copy a user calibration (MSUserCal.bin and its index).

Every scan gets its own record: the default calibration with a changed scale and time offset (fixed
random seed); every third scan gets offset 0 instead, the default calibration. Used for the
user_calibration_* cases of crates/rawbridge/tests/agilent_public_data.rs.

usage: agilent_user_calibration.py RUN.d COPY.d CALIBRATION_ID < scan ids, one per line
CALIBRATION_ID is the scans' DefaultCalibrationID in DefaultMassCal.xml (1 positive, 2 negative).
"""

import random
import re
import shutil
import struct
import sys
from pathlib import Path


def main() -> None:
    source, copy, calibration_id = sys.argv[1:4]
    scans = [int(line) for line in sys.stdin]
    shutil.copytree(source, copy)
    acq = Path(copy) / "AcqData"
    xml = (acq / "DefaultMassCal.xml").read_text()
    xml = xml.split(f'DefaultCalibrationID="{calibration_id}"')[1]
    default = [float(v or 0) for v in re.findall(r'Value Number="\d+">([^<]*)', xml)][:10]
    rng = random.Random(5)
    records, index = b"", b""
    for k, scan in enumerate(scans):
        values = list(default)
        values[0] *= 1 + rng.uniform(-2e-5, 2e-5)
        values[1] += rng.uniform(-0.5, 0.5)
        offset = 0 if k % 3 == 1 else 72 + 84 * k
        records += struct.pack("<i10d", 10, *values)
        index += struct.pack("<idq", scan, 0.0, offset)
    head = bytes(66) + struct.pack("<i", 1)
    (acq / "MSUserCal.bin").write_bytes(b"\x12\x01" + head + records)
    (acq / "MSUserCalIndex.bin").write_bytes(
        b"\x11\x01" + head + struct.pack("<i", len(scans)) + index
    )


if __name__ == "__main__":
    main()
