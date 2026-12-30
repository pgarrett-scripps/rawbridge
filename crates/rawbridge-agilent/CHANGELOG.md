# Changelog

All notable changes to rawbridge-agilent (formerly sage-plus-agilent). Versions follow Semantic Versioning.

## [Unreleased]

- Fixed: Q-TOF All Ions scans at a collision energy are MS level 2 and have their energy, as in ProteoWizard. They are
  stored as MS1 and were returned so. `ScanRecord::is_all_ions` tells them; `ScanRecord::ms_level` is still as stored.
- Fixed: the collision energy of MRM scans with an energy per product is `None`: it is in the acquisition method, and
  the record's 0 was returned.
- Fixed: `read_spectrum` and `ims_profile` give the empty drift scans of demultiplexed 6560 files without points; they were
  refused as cut short. A block that is really cut short, with a total ion current, is still refused.

## [0.1.0] - 2026-12-28

- `AgilentDataset` has the methods every rawbridge reader has: `open`, `info` (a `RunInfo`: instrument, serial
  number, start time, software, acquisition type), `len`, `is_empty` and `warnings`. The native calls stay
  (`read_spectrum`, `find_spectrum`, `read_trace`), with `runs` and `traces` listing what they take.
  The imaging traits `Dataset` and `FormatReader`, their other methods and the re-exported core are gone.
- Fixed: values that are missing or unexpected in the file no longer fall back to a default that
  can give wrong m/z, intensities, times or MS levels; the scan or the file is refused. Cases: an
  unreadable `MSMassCal.bin` record (used the default calibration), a calibration that does not fit
  its use flags or has an unreadable coefficient or an unknown step (dropped or zeroed the
  polynomial), centroids without a calibration (returned flight times as m/z), a profile bin width
  of 0, 8-byte abundances matching `MaxY` in neither number type, a missing or incomplete
  `MSScan.xsd`, a frame without a time or of an unknown class.
- Added: deflate-compressed profile blocks (`MSScan.bin` header word 128, a 2021 G6520B file).
- Changed: profile and ion-mobility m/z evaluate the calibration's polynomial at whole
  nanoseconds, as MHDAC and MIDAC do (`Calibration::profile_mz`); the change is below 1e-9 relative.
- Fixed: ion-mobility runs recalibrated by IM-MS Reprocessor used each frame's own calibration;
  now the mean over the frames, as MIDAC, or a refusal where that is not verified. The mean is
  inferred from one run (MSV000090864).
- Fixed: a calibration saved after the acquisition (`MSUserCal.bin`, from MassHunter Qualitative
  Analysis) was ignored without a message; it is now applied, as MHDAC does.
- Forked from OpenReadout v0.5.0 (f529b57): `openreadout-agilent-ms`, the `openreadout-core`
  modules it uses (now the crate `rawbridge-core`) and the LZF decoder.
- Fixed: device signals (`*.cd`/`*.cg`) are attributed to the device their file stem names
  (`DAD1` = first DAD in `Devices.xml`); the header word read as the device id is not the
  `DeviceID`. Before, the DAD trace of the ProteoWizard DAD fixture had no device and a
  `TCC1` temperature trace was attributed to the mass spectrometer. `device_id` in trace
  `extra` is now the matched `DeviceID`.
- Fixed: in a layout-5 file, a stored centroid list of one point beside a profile was read as a
  one-bin quadrupole profile (both are 12 bytes), so the centroid view returned a profile
  (PXD073416 scan 14213).
- Tests: `scripts/fetch_public_fixtures.py` downloads the public ProteoWizard Agilent fixtures
  (pwiz 699dd48, SHA-256 checked); `tests/public_fixtures.rs` runs on them with `--ignored`.
