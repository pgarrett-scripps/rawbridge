#!/usr/bin/env python3
"""Edited calibration.sqlite files for the BAF recalibration test (tests/bruker_baf_public_data.rs).

usage: edit_baf_states.py calibration.sqlite OUT_DIR [NAME...]

Each edit shows one rule of the calibration state pwiz applies. pwiz msconvert 3.0.26121 converted a
WRITABLE copy of the acquisition with each edited file: on a read-only folder it ignores the states.
"""

import pathlib
import shutil
import sqlite3
import sys

K = "UPDATE FrameMzCalibration SET C1 = C1 * 1.0001"  # 100 ppm
EDITS = {
    # The highest Id applies, whatever its date.
    "state2": [K + " WHERE CalibrationState = 2"],
    "state2-older": [
        K + " WHERE CalibrationState = 2",
        "UPDATE CalibrationState SET DateTime = '2020-01-01T00:00:00.000+02:00' WHERE Id = 2",
    ],
    # A state without a row for every spectrum is passed over: state 1, then none.
    "state2-gap": [
        K + " WHERE CalibrationState = 2",
        "DELETE FROM FrameMzCalibrationMapping WHERE CalibrationState = 2 AND FrameId = 5",
    ],
    "both-gap": ["DELETE FROM FrameMzCalibrationMapping WHERE FrameId = 5"],
    # The state's own delay applies.
    "delay": ["UPDATE DigitizerConstants SET DigitizerDelay = DigitizerDelay + 100"],
    # The state applies when Calibrator.ami says something else.
    "not-ami": [K],
}


def main() -> None:
    source, out = pathlib.Path(sys.argv[1]), pathlib.Path(sys.argv[2])
    for name in sys.argv[3:] or EDITS:
        path = out / name / "calibration.sqlite"
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(source, path)
        db = sqlite3.connect(path)
        for sql in EDITS[name]:
            db.execute(sql)
        db.commit()
        db.close()
        print(path)


if __name__ == "__main__":
    main()
