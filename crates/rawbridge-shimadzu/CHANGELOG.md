# Changelog

All notable changes to rawbridge-shimadzu (formerly sage-plus-shimadzu). The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [Unreleased]

- SRM: the top bit of a stored intensity is a flag and no longer part of the count. New
  `SrmFile::smoothed_chromatogram` and `smoothed_tic`: the values Shimadzu's SDK returns, smoothed by the
  file's settings; `chromatogram` and `tic` stay the stored counts. `LcdFile::tic` follows the same settings.
  `Mass Parameters` records of version 7 are read.
- Files are refused where a missing or unexpected value was read as a default: no usable
  `Tuning Results` serial (was: first calibration table), no `Mass Correction Cache` or no entry
  for a polarity (was: no correction), an unknown field in a calibration table (was: point left
  out of the fit), an SRM block mode other than 0x0D18 or 0xCD18 (was: positive), a scan event
  polarity or survey intensity of the wrong type (was: absent), and a precursor whose nearest
  survey peak is over 0.01 m/z away (was: that peak's m/z). No verified file is affected.
- Single-quadrupole LCMS-2020 data (`Mass Raw Data`): `QuadFile`, and `kind()` to pick the
  reader by the data stream present. Verified on every scan of MetaboLights MTBLS1960 `st.lcd`.
- TOF calibration: the first table of the polarity, or the third when the instrument serial in
  `Tuning Results` is `NotDecided` (was: third unless a mass correction is present), which puts
  MTBLS14820 on pwiz's m/z. Scan header byte 0x25 (0 or 1) is accepted; the value width is the
  byte at 0x24.
- Import the clean-room Shimadzu LabSolutions `.lcd` decoder from msconvert-rs
  (`crates/reader-shimadzu/src/lcd.rs` at 94b5184) with its history, as a standalone crate
  with its own `Error` type in place of msconvert-rs's `msc_io::Error`.
- Data-dependent MS/MS (DDA) and positive polarity: multiple scan events, MS2 spectra with
  precursor m/z (`QtofSpectrum::precursor_mz`), post-acquisition mass correction, centroid
  intensity widths 1/2/4, repeat tokens in profile data, empty scans. Verified on every scan of
  two public LCMS-9030 DDA runs (MetaboLights MTBLS13204) against pwiz msconvert. Precursor
  charge is not reported. The TIC of files with MS2 scans fails closed.
- Fixture tests against ProteoWizard's reference mzML for its Shimadzu test data: profile
  and centroid arrays, TIC and scan metadata bit for bit; the triple-quadrupole SRM file
  fails closed.
