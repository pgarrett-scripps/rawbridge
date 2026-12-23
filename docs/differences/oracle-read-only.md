# pwiz on a read-only run folder

pwiz's vendor libraries may open or write files inside a run folder. Until 2026-12-22 all our reference conversions
were made with the run mounted read-only. So each local run was converted twice with msconvert 3.0.26121, once read-only and
once on a fresh writable copy, and the SHA-256 of the output files compared. Two conversions per run: the first 2,000
spectra, and `peakPicking vendor` on the first 400. Runs above 330 MB were left out, except one Waters run.

| Format | Runs | Output differs | Remarks |
|---|---|---|---|
| Bruker TDF | 31 | 8 | exactly the 8 runs with a `calibration.sqlite`; 2 others fail both ways |
| Bruker TSF | 7 | 1 | the 1 run with a `calibration.sqlite`; 2 others fail both ways |
| Bruker BAF | 4 | 0 | writable: pwiz leaves an `analysis.sqlite` in the folder |
| Agilent | 21 | 0 | |
| SCIEX | 31 | 0 | |
| Shimadzu | 9 | 0 | 2 fail both ways |
| Thermo | 25 | 0 | one writable conversion crashed (exit 9); five repeats each way were identical |
| Waters | 15 | 0 | none holds `lmgt.inf`, which pwiz deletes on a writable folder; 3 fail both ways with `peakPicking vendor` |
| UIMF | 15 | 0 | 3 fail both ways |
| Mobilion | 5 | 0 | |

- `calibration.sqlite` holds a timsTOF run's recalibration, made after acquisition. pwiz applies it only if the folder is
  writable, and says nothing if it is not.
- A run that fails both ways shows nothing about the mount.
- No run of the parity matrix (`parity/fixtures.toml`) holds one of the two files, so its references stand.

What the harness does now (`parity/src/msparity/oracle.py`): every pwiz call on a vendor run gets its own writable
copy, which is thrown away; the original is never mounted writable. An older read-only result is still used, unless the run
holds `calibration.sqlite` or `lmgt.inf` (`WRITABLE_ONLY_FILES`). Open formats stay on a read-only mount.
