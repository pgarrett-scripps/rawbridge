#!/usr/bin/env python3
"""Derive the UIMF variants tested by tests/uimf_public_data.rs from BSA_10ugml_CID.UIMF.

usage: derive.py BSA_10ugml_CID.UIMF OUT_DIR

Each variant changes stored values the public files do not cover; pwiz msconvert 3.0.26121
converts the results, and those conversions are the test references.
"""

import pathlib
import shutil
import sqlite3
import sys

VARIANTS = {
    # Frame_Scans rows stored in reverse; the unique (FrameNum, ScanNum) index stays.
    "shuffled": [
        "CREATE TEMP TABLE t AS SELECT * FROM Frame_Scans ORDER BY rowid DESC",
        "DELETE FROM Frame_Scans",
        "INSERT INTO Frame_Scans SELECT * FROM t ORDER BY rowid",
    ],
    # Calibration (3) and prescan (4) frames.
    "frametypes": [
        "UPDATE Frame_Parameters SET FrameType = 3 WHERE FrameNum % 10 = 3",
        "UPDATE Frame_Parameters SET FrameType = 4 WHERE FrameNum % 10 = 4",
    ],
    # TOF bin width other than 1 ns and a TOF correction time.
    "binwidth": ["UPDATE Global_Parameters SET BinWidth = 0.5, TOFCorrectionTime = 12.5"],
    # Residual mass calibration coefficients.
    "coefficients": ["UPDATE Frame_Parameters SET a2 = 0.01, b2 = 0.001"],
    # Which pressure normalises the drift time: PressureBack, else the rear funnel's, else the
    # trap's, else none.
    "pressures": [
        "UPDATE Frame_Parameters SET PressureBack = 0",
        "UPDATE Frame_Parameters SET RearIonFunnelPressure = 4.1, IonFunnelTrapPressure = 3.9 WHERE FrameNum % 4 = 1",
        "UPDATE Frame_Parameters SET IonFunnelTrapPressure = 3.9 WHERE FrameNum % 4 = 2",
        "UPDATE Frame_Parameters SET PressureBack = 4.2 WHERE FrameNum % 4 = 3",
    ],
    # Refused by the reader. UIMFLibrary takes the older tables' pressures to be mTorr when a
    # column is above 100 on average, and then divides all but PressureBack by 1000.
    "mtorr": [
        "UPDATE Frame_Parameters SET PressureBack = 0, RearIonFunnelPressure = 4100, IonFunnelTrapPressure = 3900"
    ],
    "nullpressure": ["UPDATE Frame_Parameters SET PressureBack = NULL WHERE FrameNum % 5 = 1"],
    "negativepressure": ["UPDATE Frame_Parameters SET PressureBack = -4.0 WHERE FrameNum % 5 = 1"],
    "textpressure": ["UPDATE Frame_Parameters SET PressureBack = 'x' WHERE FrameNum % 5 = 1"],
    # Scans without intensities.
    "nullblob": ["UPDATE Frame_Scans SET Intensities = NULL WHERE rowid % 7 = 3"],
    "emptyblob": ["UPDATE Frame_Scans SET Intensities = x'' WHERE rowid % 7 = 3"],
}


def main() -> None:
    source, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    out.mkdir(parents=True, exist_ok=True)
    for name, statements in VARIANTS.items():
        path = out / f"BSA_{name}.UIMF"
        shutil.copyfile(source, path)
        db = sqlite3.connect(path)
        for sql in statements:
            db.execute(sql)
        db.commit()
        db.close()
        print(path)


if __name__ == "__main__":
    main()
