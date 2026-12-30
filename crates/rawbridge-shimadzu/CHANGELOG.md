# Changelog

All notable changes to rawbridge-shimadzu (formerly sage-plus-shimadzu). The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

- Opening a file and reading a scan take only the bytes needed. Every scan header read took up to 1 MiB of the
  file with it: 15 GB for a 101 MB file. The OLE2 container is read with rawbridge-core and no longer with the
  `cfb` crate.
- A Q-TOF file whose intensity divisor makes every intensity 0 is refused at opening. A divisor of 2^63 panicked,
  and larger ones could give wrong intensities.
- `ScanFile::scan_mode`: full, SIM, product ion, precursor ion or neutral loss scan.
- `QtofSpectrum::precursor_mz` of triple-quadrupole scans is that of product ion scans only. For the others it was the
  start of the range, the first SIM ion, the fixed product ion or the loss, which msconvert writes: now in
  `msconvert_precursor_mz`.

## [0.1.0] - 2026-12-28

- `Reader` has the methods every rawbridge reader has: `open`, `info` (a `RunInfo`: instrument, serial
  number, start time, software, acquisition type), `len`, `is_empty` and `warnings`. New; it opens any of the four data kinds,
  whose own types have the methods too (`len` was `scan_count`, `warnings` was `notes`).
- Triple-quadrupole scans: `ScanFile`, and `LcdKind::TripleQuadScans` for such files (was: `LcdKind::Srm`, and
  `SrmFile::open` refused them).
- SRM: the top bit of a stored intensity is a flag and no longer part of the count. New
  `SrmFile::smoothed_chromatogram` and `smoothed_tic`: the values Shimadzu's SDK returns, smoothed by the
  file's settings; `chromatogram` and `tic` stay the stored counts. `LcdFile::tic` follows the same settings.
  Negative polarity, `Mass Parameters` records of versions 7 and 22, and the uncompressed blocks and
  method parameters of older files (LCMS-8040) are read. `SrmTransition::segment` is the SDK's number.
- Q-TOF: `QTFL RawData/Status` names the calibration table (was: guessed from the serial number, wrong for
  MSV000084197). Files without a mass correction cache whose settings ask for none, corrections without a
  constant term, centroid-only runs, 72-byte scan headers and intensity divisors that are multiples of 8 are
  read. Profiles are cut at the m/z window, with interpolated end points. m/z ties round as the vendor's.
  A precursor m/z is the recorded one with the mass correction (was: that of the survey peak it names, and a
  scan was refused without such a peak). `QtofSpectrum::precursor_charge`: the charges the SDK reports.
- Files are refused where a missing or unexpected value was read as a default: no known
  calibration table number (was: first calibration table), no `Mass Correction Cache` while the settings
  ask for a correction, or no entry for a polarity (was: no correction), an unknown field in a calibration table (was: point left
  out of the fit), an unknown SRM block mode (was: positive), a scan event
  polarity or survey intensity of the wrong type (was: absent). No verified file is affected.
- Single-quadrupole LCMS-2020 data (`Mass Raw Data`): `QuadFile`, and `kind()` to pick the
  reader by the data stream present. Verified on every scan of MetaboLights MTBLS1960 `st.lcd`.
- Scan header byte 0x25 (0 or 1) is accepted; the value width is the
  byte at 0x24.
- Import the clean-room Shimadzu LabSolutions `.lcd` decoder from msconvert-rs
  (`crates/reader-shimadzu/src/lcd.rs` at 94b5184) with its history, as a standalone crate
  with its own `Error` type in place of msconvert-rs's `msc_io::Error`.
- Data-dependent MS/MS (DDA) and positive polarity: multiple scan events, MS2 spectra with
  precursor m/z (`QtofSpectrum::precursor_mz`), post-acquisition mass correction, centroid
  intensity widths 1/2/4, repeat tokens in profile data, empty scans. Verified on every scan of
  two public LCMS-9030 DDA runs (MetaboLights MTBLS13204) against pwiz msconvert. The TIC of files with MS2 scans fails closed.
- Fixture tests against ProteoWizard's reference mzML for its Shimadzu test data: profile
  and centroid arrays, TIC and scan metadata bit for bit.
