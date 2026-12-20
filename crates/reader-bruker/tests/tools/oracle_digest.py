"""Per-frame digest of a pwiz msconvert mzML of a timsTOF .d, for a committed test.

One line per frame, in spectrum order: frame id, first spectrum index, number of spectra,
total points, intensity sum and m/z sum (float64, summed in spectrum order). Standard
library only. Usage: python3 -I oracle_digest.py ORACLE.mzML > digest.tsv
"""
import base64, re, struct, sys, zlib
import xml.etree.ElementTree as ET

NS = "{http://psi.hupo.org/ms/mzml}"
rows = {}
order = []
for _, el in ET.iterparse(sys.argv[1], events=("end",)):
    if el.tag != NS + "spectrum":
        continue
    sid = el.get("id")
    m = re.search(r"frame=(\d+)", sid)
    frame = int(m.group(1))
    arrays = {}
    for bda in el.iter(NS + "binaryDataArray"):
        acc = {p.get("accession") for p in bda.iter(NS + "cvParam")}
        kind = "mz" if "MS:1000514" in acc else "int" if "MS:1000515" in acc else None
        if kind is None:
            continue
        raw = base64.b64decode(bda.find(NS + "binary").text or "")
        if raw and "MS:1000574" in acc:
            raw = zlib.decompress(raw)
        fmt = "d" if "MS:1000523" in acc else "f"
        arrays[kind] = struct.unpack(f"<{len(raw) // struct.calcsize(fmt)}{fmt}", raw)
    if frame not in rows:
        rows[frame] = [int(el.get("index")), 0, 0, 0.0, 0.0]
        order.append(frame)
    r = rows[frame]
    r[1] += 1
    r[2] += len(arrays.get("int", ()))
    r[3] += sum(arrays.get("int", ()))
    r[4] += sum(arrays.get("mz", ()))
    el.clear()
print("frame\tfirst_index\tspectra\tpoints\tintensity_sum\tmz_sum")
for f in order:
    i, n, p, s, mz = rows[f]
    print(f"{f}\t{i}\t{n}\t{p}\t{s!r}\t{mz!r}")
