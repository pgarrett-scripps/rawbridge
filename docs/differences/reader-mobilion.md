# reader-mobilion

Mobilion `.mbi` input (`crates/rawbridge/src/adapters/mobilion`, cargo feature `mobilion`): SLIM ion mobility TOF data
in HDF5. The pwiz code is ported. The calls it makes to Mobilion's MBI SDK are answered from the HDF5 datasets, read
with `hdf5-pure`. The layout and formulas were worked out from public files and msconvert's output for them; no SDK
code, header or binary was used.

## Evidence

`crates/rawbridge/tests/mobilion_public_data.rs` compares spectra, the whole TIC and the run metadata with pwiz
3.0.26121 output at 64-bit, with no differences at a relative tolerance of 1e-10. "Combined" is
`--combineIonMobilitySpectra`, "no zeros" is `--ignoreMissingZeroSamples`.

| File | Compared | Covers |
| --- | --- | --- |
| pwiz `2024-02-16-16.02.20-CCS Calibration_02.mbi` (6546) | all 15 frames and all 11773 drift scans, each also with no zeros | `mz_residual_terms` |
| pwiz `ExampleTuneMix_binned5.mbi` (6545, 2020) | all 29 frames and all 19570 drift scans, each also with no zeros | older `residual_terms`; stored zeros |
| PRIDE PXD068773 `2024-11-09_17.47.05-50fmolQQ_200S-updated.mbi` (6545, CC0) | 64 of 829 frames, 4000 of 1603611 drift scans | alternating MS1 and MS2 frames |

`peakPicking` gives the same peaks as pwiz on every spectrum compared (2026-12-21): `vendor`, `true 1-`, `false 1-`
and `cwt msLevel=1-` on both pwiz files, as drift scans and combined frames, and `vendor` on the first 10 combined
frames of the PXD068773 file. pwiz has no vendor centroiding for Mobilion, so its `vendor` is the local maximum picker
too. The peaks can depend on the last bit of m/z, so the order of operations in `Calibration::mz` matters.

## Format

- Frame N (from 1) is `/data-cubes/frame-N-data`, with its metadata as string attributes of
  `/data-description/frame-N-metadata`.
- A frame is compressed sparse rows, one per drift scan: `index-positions` and `index-counts` hold the first run and
  first intensity of each scan, `data-positions` the runs `[start, end)` of TOF sample indices, `data-counts` the
  intensities.
- m/z = (slope · (t − intercept))² · (1 − P(t) · 1e-6), with t = index / `adc-sample-rate` in µs and P the polynomial
  `mz_residual_terms` of `cal-ms-traditional`, in ppm.
- Drift time = drift scan (from 0) · `frm-dt-period`, in ms.

## pwiz behaviour kept

These follow msconvert and may surprise a user of the data:

- **The TIC's times are in seconds but labelled minutes.**
- **Every drift scan carries the total ion current of its whole frame.**
- **MS2 spectra carry a placeholder precursor.** A frame with a collision energy is all-ions fragmentation: the
  isolation window is the whole m/z range and the selected ion its middle.
- **The older `residual_terms` calibration is not applied**, only `mz_residual_terms`. In the 2020 file the two
  differ by up to 137 ppm. A file with non-zero `residual_terms` and no `mz_residual_terms` prints one warning.
- `--ignoreMissingZeroSamples` leaves out the zeros pwiz adds around each run; zeros stored in the file stay.

## Differences from pwiz

- m/z is computed with the formula above, not with the SDK's code: 0.1 to 0.2% of the 64-bit m/z values of the two
  pwiz files differ, by at most 1e-15 relative (the last bits). This is why their 64-bit parity cells are tier A; the
  32-bit ones are tier B. Intensities and everything else are equal.
- pwiz refuses paths with characters outside ASCII (a limit of the SDK); they are read here.

## Fails closed

No public file verifies these, so they are refused with the reason:

- multiplexed frames (`frm-mux-gate` other than 0, or a `frm-mux-sequence`);
- collision energy setpoints that are negative, or some 0 and some not (the MS level is then unclear);
- a `cal-ms-polynomial` or an unknown term in `cal-ms-traditional`;
- arrays other than 32-bit integers.

Conversion between drift time and CCS (`cal-ccs`) is not implemented; no filter here uses it.

## Read with a warning (2026-12-24)

What no spectrum needs does not refuse a run. It is left out, with one warning per cause that names it
(stderr, and `ReadReport.notes` in the library):

- Negative polarity is written as such, as pwiz's code does; no negative file was available to compare.
- The collision energy of a frame with several setpoints above 0 V. The frame is MS2.
- The software version, the instrument model and the start time, when absent or unreadable. As in pwiz, the fraction
  of a second is optional and the UTC offset is not looked at.
- An `acq-num-frames` that differs from the frames in the file: those in the file are read.

## Memory

Opening a file reads the metadata of every frame. Points are read one frame at a time.
