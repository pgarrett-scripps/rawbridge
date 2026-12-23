"""Cut frames FIRST..LAST of a timsTOF .d into a new .d, renumbered from 1.

ddaPASEF frames whose precursors come from an MS1 frame before FIRST are left out (their
precursor rows would point outside the slice). Keeps the rows that belong to the kept
frames (Frames, FrameProperties, PasefFrameMsMsInfo, Precursors whose Parent is kept,
FrameMsMsInfo, DiaFrameMsMsInfo, PrmFrameMsMsInfo), copies each frame's tdf_bin block
unchanged and rewrites TimsId to the new offsets. The run's chromatography-data.sqlite is
not copied.

BLANK ids (numbered in the slice) are stored as the instrument stores a frame without peaks:
an 8-byte header (block length 8, NumScans) and NumPeaks = MaxIntensity =
SummedIntensities = 0.

Usage: python3 -I slice_tdf.py SRC.d DST.d FIRST LAST [BLANK_NEW_ID ...]
"""
import shutil, sqlite3, struct, sys
from pathlib import Path

src, dst, first, last = Path(sys.argv[1]), Path(sys.argv[2]), int(sys.argv[3]), int(sys.argv[4])
blank_new = {int(x) for x in sys.argv[5:]}
dst.mkdir(parents=True)
shutil.copyfile(src / "analysis.tdf", dst / "analysis.tdf")
c = sqlite3.connect(dst / "analysis.tdf")
tables = {r[0] for r in c.execute("select name from sqlite_master where type='table'")}
rows = c.execute("select Id, TimsId, NumScans from Frames where Id between ? and ? order by Id", (first, last)).fetchall()
assert len(rows) == last - first + 1
orphans = set()
if "PasefFrameMsMsInfo" in tables:
    orphans = {f for (f,) in c.execute(
        "select distinct f.Frame from PasefFrameMsMsInfo f join Precursors p on p.Id = f.Precursor "
        "where f.Frame between ? and ? and p.Parent < ?", (first, last, first))}
kept = [r for r in rows if r[0] not in orphans]
new_id = {fid: k + 1 for k, (fid, _, _) in enumerate(kept)}
binsrc = open(src / "analysis.tdf_bin", "rb")
out = open(dst / "analysis.tdf_bin", "wb")
for fid, tims, nscans in kept:
    binsrc.seek(tims)
    head = binsrc.read(4)
    (n,) = struct.unpack("<I", head)
    block = head + binsrc.read(n - 4)
    assert len(block) == n
    pos = out.tell()
    if new_id[fid] in blank_new:
        block = struct.pack("<II", 8, nscans)
        c.execute("update Frames set NumPeaks=0, MaxIntensity=0, SummedIntensities=0 where Id=?", (fid,))
    out.write(block)
    c.execute("update Frames set TimsId=? where Id=?", (pos, fid))
out.close()
c.execute("create temp table remap (old integer primary key, new integer)")
c.executemany("insert into remap values (?, ?)", new_id.items())
c.execute("delete from Frames where Id not in (select old from remap)")
c.execute("update Frames set Id = (select new from remap where old = Frames.Id)")
for t in ("FrameProperties", "PasefFrameMsMsInfo", "FrameMsMsInfo", "DiaFrameMsMsInfo",
          "PrmFrameMsMsInfo", "PrmFrameMeasurementMode", "ErrorLog"):
    if t in tables:
        c.execute(f"delete from {t} where Frame not in (select old from remap)")
        c.execute(f"update {t} set Frame = (select new from remap where old = {t}.Frame)")
if "FrameMsMsInfo" in tables:
    c.execute("update FrameMsMsInfo set Parent = (select new from remap where old = Parent) where Parent is not null")
if "Precursors" in tables:
    c.execute("delete from Precursors where Parent not in (select old from remap)")
    c.execute("update Precursors set Parent = (select new from remap where old = Precursors.Parent)")
    if "PasefFrameMsMsInfo" in tables:
        bad = c.execute("select count(*) from PasefFrameMsMsInfo where Precursor not in (select Id from Precursors)").fetchone()[0]
        assert bad == 0, f"{bad} PASEF rows point outside the slice"
if "Segments" in tables:
    c.execute("update Segments set FirstFrame=1, LastFrame=?", (len(kept),))
c.commit()
c.execute("vacuum")
c.close()
cal = src / "calibration.sqlite"
if cal.exists():
    # The calibration rows and mappings of the kept frames, renumbered with them.
    shutil.copyfile(cal, dst / "calibration.sqlite")
    k = sqlite3.connect(dst / "calibration.sqlite")
    k.execute("pragma journal_mode=wal")
    k.execute("create temp table remap (old integer primary key, new integer)")
    k.executemany("insert into remap values (?, ?)", new_id.items())
    for t in ("FrameMzCalibrationMapping", "TimsCalibrationMapping"):
        k.execute(f"delete from {t} where FrameId not in (select old from remap)")
        k.execute(f"update {t} set FrameId = (select new from remap where old = {t}.FrameId)")
    k.execute("delete from FrameMzCalibration where not exists (select 1 from FrameMzCalibrationMapping m "
              "where m.CalibrationState = FrameMzCalibration.CalibrationState and m.FrameMzCalibrationId = FrameMzCalibration.Id)")
    k.execute("delete from LcMsLockMassCalibrationDiagnostic")
    k.commit()
    k.execute("vacuum")
    k.execute("pragma wal_checkpoint(truncate)")
    k.close()
    for x in ("-wal", "-shm"):
        (dst / ("calibration.sqlite" + x)).unlink(missing_ok=True)
print(dst, len(kept), "frames", sum(p.stat().st_size for p in dst.iterdir()), "bytes; dropped", sorted(orphans))
