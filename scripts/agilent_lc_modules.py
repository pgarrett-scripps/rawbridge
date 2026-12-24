#!/usr/bin/env python3
"""Copies of an Agilent run whose LC module has another Devices.xml type code, for msconvert.

Shows which signals pwiz writes for which type code (SignalModule in
crates/rawbridge/src/adapters/agilent/data.rs). For each code, OUT/pump_NNN.d gives it to the capillary
pump of RUN.d (PXD001507 HemocyteCellIngelS4_6.d: instrument curves Pressure and Flow, signal kind 2) and
OUT/detector_NNN.d to an added module with the detector signal (kind 1) of DAD.d (MTBLS8088
P_UV2_2_allions.d). Codes 1 to 6 are mass spectrometers and are left out.

usage: agilent_lc_modules.py RUN.d DAD.d OUT
"""

import shutil
import sys
from pathlib import Path

DEVICE = """  <Device DeviceID="9">
    <Name>DAD</Name>
    <ModelNumber>G9999A</ModelNumber>
    <OrdinalNumber>1</OrdinalNumber>
    <SerialNumber>X1</SerialNumber>
    <Type>{}</Type>
    <StoredDataType>2</StoredDataType>
    <Delay>0</Delay>
  </Device>
</Devices>"""


def main() -> None:
    run, dad, out = (Path(a) for a in sys.argv[1:4])
    for code in [0, *range(7, 61), 64, 99, 100]:
        for kind in ("pump", "detector"):
            copy = out / f"{kind}_{code:03}.d"
            shutil.copytree(run, copy)
            path = copy / "AcqData" / "Devices.xml"
            xml = path.read_text(encoding="utf-8-sig")
            if kind == "pump":
                assert "<Type>33</Type>" in xml
                xml = xml.replace("<Type>33</Type>", f"<Type>{code}</Type>")
            else:
                xml = xml.replace("</Devices>", DEVICE.format(code))
                for ext in ("cd", "cg"):
                    shutil.copy(dad / "AcqData" / f"DAD1.{ext}", path.parent)
            path.write_text(xml, encoding="utf-8")


if __name__ == "__main__":
    main()
