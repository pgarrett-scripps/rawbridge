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
