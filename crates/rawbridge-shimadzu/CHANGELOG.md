# Changelog

All notable changes to sage-plus-shimadzu are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## Unreleased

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
