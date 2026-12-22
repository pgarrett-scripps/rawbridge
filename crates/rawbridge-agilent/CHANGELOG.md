# Changelog

All notable changes to sage-plus-agilent. Versions follow Semantic Versioning.

## [Unreleased]

- Forked from OpenReadout v0.5.0 (f529b57): `openreadout-agilent-ms`, the `openreadout-core`
  modules it uses (now `sage_plus_agilent::core`) and the LZF decoder.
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
