# Differences from msconvert 3.0.26121 (ed8dc8a)

Every parity cell below tier C, with its cause, and every mode that fails closed.

- **Full cell list:** [differences/matrix-cells.md](differences/matrix-cells.md), generated from the last full matrix by `parity/parity report-differences MATRIX --out docs/differences/matrix-cells.md`. Regenerate it after every full run. A cell no rule explains appears there under "Unclassified".
- **Tiers:** C byte-exact, B canonical text, A semantic (the acceptance bar), E both fail identically, UB oracle undefined behaviour. Definitions are in [parity/README.md](../parity/README.md#tiers).
- **Detail:** each area keeps its measured differences in its own file under `differences/` (list at the end).

## Last full matrix

Matrix of 2026-12-16 (candidate `8d1f812ee385`, 1084 cells), with its 54 Thermo RAW cells rerun on sage-plus-raw 0.3.0 the same day and its 39 Bruker TDF/TSF cells rerun on sage-plus-tdf 0.3.0 on 2026-12-17: 42 C, 835 B, 48 A, 106 E, 12 UB, 41 fail. The two LTQ Velos conversion cells moved from fail to B; 15 Bruker cells moved from fail to A or B (TSF profile spectra, the truncated Hela_QC_PASEF frame, and the urine `Pressure` unit fixed in 7a89689); no cell regressed. The candidate binary predates the last Waters change (679cea5), which makes the 4 HDMSe `peakPicking vendor` cells fail closed instead of differing.

**zlib bytes.** The matrix candidate was built with the whole workspace including the since-retired legacy crates, which switched flate2 to C zlib. Since branch `rb/c-features`, `rawbridge-cli` (crates/app) enables flate2's C zlib backend only with its cargo feature `pwiz-zlib-bytes` (off by default, on in release binaries and in the parity harness build). With it, `rawbridge` and `msconvert` (`--features msconvert-bin`) reproduce pwiz's zlib streams byte for byte and zlib cells reach B/C. Without it (a plain `cargo install rawbridge-cli`, rawbridge_msdata::numcodec alone, the fuzz targets) flate2 uses zlib-rs, whose streams differ from pwiz (same values; `encodedLength` differs), so those cells are tier A. The CI mini parity test masks zlib payloads for this reason.

## Causes below tier C

| Cause | Tier | Cells | Why | Detail |
| --- | --- | --- | --- | --- |
| Input location | B | 787 | `sourceFile/@location` names the input directory: `file:///Z:\in` under the oracle's Wine, the real directory natively. Index offsets and checksums shift with it. Everything else is byte-identical, zlib streams included. | [parity README](../parity/README.md#tiers) |
| `CreationDate` header | B | 48 | MS1/MS2/CMS1/CMS2 headers hold the conversion time. | [ms12](differences/ms12.md) |
| Array values, last bits | A | 32 | Vendor calibration arithmetic is reconstructed, not ported, so some m/z or intensity values differ in the last bits (for example 1464.872770320205 vs 1464.8727703202057). Payloads and `encodedLength` change with them. Within the fixture tolerance. | [thermo](differences/reader-thermo.md), [bruker](differences/reader-bruker.md), [bruker-baf](differences/reader-bruker-baf.md), [waters](differences/reader-waters.md), [agilent](differences/reader-agilent.md), [shimadzu](differences/reader-shimadzu.md) |
| Metadata value, last digit | A | 16 | A float metadata value (CCS, ion mobility limits, lowest observed m/z, msprefix score) prints with a different last digit (1-4 ulp). | [bruker](differences/reader-bruker.md), [thermo](differences/reader-thermo.md), [precursor](differences/filters-precursor.md) |
| Oracle error reproduced | E | 106 | The oracle exits non-zero without output; the candidate gives the same exit code and stderr. A pass. | [parity README](../parity/README.md#tiers) |
| Oracle undefined behaviour | UB | 12 | The oracle crashes or writes uninitialised memory (turbocharger divide by zero, MS2Denoise on ion mobility data, zeroSamples `addMissing` heap reads, demux `overlap_only` on MSX). The candidate fails cleanly. | [fixtures.toml](../parity/fixtures.toml), [demux](differences/filters-demux.md) |
| Thermo: fails closed on unverified scan modes | fail | 16 | Turbo scan rate, source CID, vendor centroiding of ion-trap profile scans (matrix of 2026-12-16). Turbo scans are read since 2026-12-19, and `peakPicking vendor` now runs the local maximum picker (see "Vendor peak picking"). | [thermo](differences/reader-thermo.md) |
| Thermo: non-MS controller chromatograms | fail | 4 | sage-plus-raw reads only the MS controller, so `Pump Pressure` chromatograms are missing. Spectra match. | [thermo](differences/reader-thermo.md) |
| Waters: MassLynx centroider | fail | 8 | `peakPicking vendor` on profile spectra failed closed in the matrix of 2026-12-16; it now runs the local maximum picker (see "Vendor peak picking"), so these cells differ from pwiz by design. | [waters](differences/reader-waters.md) |
| Waters HDMSe: picking on drift spectra | fail | 4 | Drift-bin m/z differ by up to 2e-7 relative, so local maximum picking differs. Fails closed since 679cea5. | [waters](differences/reader-waters.md) |
| Bruker diaPASEF: `WindowGroup` last digit | fail | 6 | 1 of 64 numbers in a text userParam differs by 1 ulp. Spectra match. | [bruker](differences/reader-bruker.md) |
| Bruker BAF: vendor centroiding | fail | 3 | Unverified, so it failed closed in the matrix of 2026-12-16; `peakPicking vendor` now runs the local maximum picker (see "Vendor peak picking"). | [bruker-baf](differences/reader-bruker-baf.md) |

## Vendor peak picking

Vendor peak picking is not supported; use `peakPicking true` (local maximum, window 3). pwiz's
`peakPicking vendor` calls the vendor DLLs; `rawbridge convert` uses no vendor centroider for any format (the Agilent and
Shimadzu adapters can return pwiz's vendor centroids through `spectrum_centroided`, oracle-tested, but
msconvert does not call it).
`--filter "peakPicking vendor ..."`, the most common msconvert invocation, still works: it runs
the local maximum picker, prints `vendor peak picking is not supported; using local maximum peak
picker` once on stderr, and records `local maximum peak picker` (not a vendor name) in the
processing method. `peakPicking true` and a bare `peakPicking` (pwiz: vendor when available) also
run the local maximum picker, without the warning. The output therefore differs from pwiz's
`peakPicking vendor` on every vendor file with profile data (Thermo FT scans: pwiz returns the
stored centroid list; rawbridge picks local maxima from the profile).

The default open picker was chosen on one file (2026-12-19): PXD007058
`SF_200217_pPeptideLibrary_pool1_HCDOT_rep1.raw` (Orbitrap HCD, profile MS1 and 3097 profile
MS2), converted with `msLevel=1-` and searched with sage 0.14.6 against human Swiss-Prot (20420
entries, reversed decoys; trypsin, 2 missed cleavages, carbamidomethyl C, phospho STY variable,
10 ppm precursor, 20 ppm fragment). Summary: `~/.cache/msconvert-rs/pp-compare/summary.txt`.

| Picker | PSMs at 1% FDR | Peptides (incl. modified forms) | Conversion (s) | mzML (MB) |
| --- | ---: | ---: | ---: | ---: |
| local maximum (`peakPicking true`) | 113 | 68 | 14.3 | 201 |
| CWT (`peakPicking cwt`, snr 1, peakSpace 0.1) | 0 | 0 | 88.7 | 59 |
| pwiz-style vendor (stored Thermo centroids, previous build, reference only) | 117 | 68 | 2.9 | 60 |

Conversions ran side by side under `ajs`, not on an idle machine: times are indicative. CWT with
its defaults lost every PSM at 1% FDR on this file and was 6x slower, so local maximum is the
default. One file; a wider comparison may revisit the choice.

## Extras (not in pwiz)

`--mzPeak` (experimental, mzPeak specification 0.9 Draft 6) has no pwiz counterpart and no parity
cell; its round trip, what it does not keep and the reader's limits are in
[differences/mzpeak.md](differences/mzpeak.md).

## Behaviour changes

- **Thermo EThcD (unreleased).** Scans flagged EThcD now report EThcD instead of ETD, as pwiz does: one
  precursor with ETD, a supplemental activation (beam-type CID) with its collision energy taken from the
  HCD reaction, and `sa` in the filter string. ETciD scans are read the same way, with CID as the
  supplemental step. Before, rawbridge-thermo named these scans ETD and msconvert refused them. Both
  storage shapes are covered: two reactions with the same precursor m/z (commit a42034f, Peng2021
  Herceptin, slice at tier A) and a supplemental reaction word flagged 0x1000 (PXD070496 ProteomeTools,
  tier A). Code that reads activation from rawbridge-thermo's `qualified_activation` sees EThcD for these
  scans now.
- **mzMLb and mz5 through hdf5-pure (unreleased, branch `rb/hdf5-pure`).** Reading mzMLb and mz5
  is pure Rust in every build. Release binaries (feature `hdf5-c-write`) write mzMLb and mz5 with
  the HDF5 C library in the HDF5 1.8 format, and pwiz reads them (36 of 36 oracle candidates).
  The default build (`cargo install rawbridge-cli`) writes mzMLb with hdf5-pure in the HDF5 1.10
  format, which pwiz 3.0.26121 (HDF5 1.8.7) cannot read; it prints one note on stderr saying so,
  and `--mz5` fails naming the feature. Values are the same either way
  ([hdf5](differences/hdf5.md)).

## Known unsupported (fails closed)

Each of these fails with an error naming the mode; none writes unverified output. Detail and the full list
per reader are in the linked file. Two cases do not fail: `peakPicking vendor` runs the local maximum picker
for every vendor with one warning on stderr ([Vendor peak picking](#vendor-peak-picking)), and Thermo files
with a pump pressure controller convert without the `Pump Pressure` chromatograms, with a warning.

| Reader or filter | Fails closed on | Unlocked by |
| --- | --- | --- |
| Thermo RAW ([thermo](differences/reader-thermo.md)) | source CID; SRM, CRM, Q1 and Q3 scan types and TSQ flat-peak data; neutral loss, neutral gain and parent scans; MSn above MS2 without SPS in RAW format 65 (formats 64 and 66 read); FAIMS together with a scan rate token (`t`, `r`) or `sa`; wideband activation; msx MS1 scans that are not SIM; SIM chromatograms of SIM scans above MS1 or of negative scans; controller types 1 and 3 (UV, PDA); RAW versions other than 64-66; analyzer, activation and reaction codes not seen with oracle output | source CID energy from the RAW decoder; oracle fixtures for each other mode. Read since 2026-12-19: turbo and rapid ion-trap scans, MS3 without SPS on RAW 66, EThcD/ETciD, `--simAsSpectra`, SIM ranges shared by two filters, FAIMS DDA |
| Bruker TDF/TSF ([bruker](differences/reader-bruker.md)) | `--passEntireDiaPasefFrame`; `sortAndJitter` with `--combineIonMobilitySpectra`; MS/MS frames without the isolation table their type implies; TDF MsMsType other than 0, 2, 8, 9; TSF profile spectra with no nonzero sample; frames whose `NumScans` scans reach past the end of `analysis.tdf_bin`; overlapping isolation windows; TDF schema major version above 3; unmapped source codes and trace units | oracle fixtures for each mode. Read since 2026-12-19: frames with no peaks (`NumPeaks` = 0), per scan and combined |
| Bruker BAF ([bruker-baf](differences/reader-bruker-baf.md)) | writers other than `BCC4_3_72_0` (apex) and `AIDA5.2.0.3` (otofControl 4.0: maXis, impact, compact), so micrOTOF, solariX, amaZon and older otofControl files; FT-ICR TOF calibrations and MS/MS; Q-TOF calibration kinds other than 3 and 10, MS3, fragmentation other than CID (ETD), negative polarity; BAF+U2 whose `.u2` is not the empty HyStar trace file; YEP, FID and U2 alone (no open decoder) | oracle fixtures; open YEP, FID and U2 decoders. Read since 2026-12-19: maXis, compact and impact II Q-TOF DDA |
| Waters ([waters](differences/reader-waters.md)) | `peakPicking` (any form) on files with profile drift-bin or SONAR-block functions; `--ignoreCalibrationScans` on files with a lock mass function; `--ddaProcessing` on ion-mobility or SONAR data, on function types other than 0, 16, 18 and on unverified `_dda.inf` shapes; `lockmassRefiner` with a reference m/z; `--srmAsSpectra` on MRM; SIR functions; `--reportSonarBins` | MassLynx lockmass reconstruction (no open source); oracle fixtures. `--ddaProcessing` on DDA without ion mobility reads and matches pwiz's references |
| SCIEX ([sciex](differences/reader-sciex.md)) | `.wiff2` (encrypted); `.wiff` without `.wiff.scan`; files holding more than one acquisition method; QTRAP scans other than MRM, MRM-triggered EPI, and single Q1 / product ion scans (Q3, EMS, ER, precursor, neutral loss, SIM; EPI on the 4000 QTRAP); `--srmAsSpectra` on several MRM experiments; scheduled MRM without stored windows; DynaMRM; more than one period; TOF polarity switching; TOF not written by Analyst TF or SCIEX OS; instruments other than 4000 QTRAP, QTRAP 4500/5500/6500/6500+, Triple Quad 7500, TripleTOF 5600/5600+/6600 and ZenoTOF 7600 | `.wiff2`: none (encryption). Others: oracle fixtures. Read: MRM (QTRAP) in either polarity, one or several experiments (polarity switching), unscheduled or scheduled with stored windows, `--srmAsSpectra` on one experiment; MRM-triggered EPI on QTRAP 5500/6500+ (m/z within 0.002 of pwiz); files of several acquisition methods (per-sample methods); Q1 and product ion scans on the QTRAP 5500; SWATH in either polarity (ZenoTOF 7600 under SCIEX OS, TripleTOF 5600/6600 under Analyst TF, fixed or rolling CE); IDA/DDA TOF in either polarity (TripleTOF 5600+ and 6600, ZenoTOF 7600), with no precursor charge, as pwiz |
| Agilent ([agilent](differences/reader-agilent.md)) | SIM scans; ion mobility (6560); Chip-cube files without MSPeak.bin (pwiz fails too); one-point MRM spectra of zero intensity with `--srmAsSpectra` (pwiz reads past the array); TOF scan types other than MS1; Q-TOF records with a profile block but no MSProfile.bin, and scan types other than MS1 and product ion; MS/MS precursors 9.89-10.09 ppm apart; scan types other than MS1, MRM, product ion and neutral loss; device signals other than DAD, VWD and pump pressure and flow | oracle fixtures for each mode. Read since 2026-12-19: TOF profiles with MSMassCal.bin (G6230B) and Q-TOF DDA centroid-only files (6550) |
| Shimadzu ([shimadzu](differences/reader-shimadzu.md)) | files without `QTFL RawData` (IT-TOF, GC-MS, triple and single quadrupole, PDA only); MS2 scans without a DDA record; MS levels above 2 | oracle fixtures. Read since 2026-12-19: DDA MS/MS and several scan events (LCMS-9030, positive and negative). Files with MS2 scans get no TIC chromatogram (warning on stderr), and charge is missing on 13 of 484 negative MS2 scans where pwiz reports 1 |
| demultiplex ([demux](differences/filters-demux.md)) | `optimization=overlap_only` on MSX data (pwiz reads outside its matrix) | none: pwiz output is undefined |
| diaUmpire ([diaumpire](differences/filters-diaumpire.md)) | `ExportPrecursorPeak`/`ExportFragmentPeak`; params without `WindowType`; windows with no peak curves | none: pwiz behaviour undefined or hangs |
| mzRefiner ([mzrefiner](differences/filters-mzrefiner.md)) | gzip-compressed identification files; protXML | reader support in a later unit |
| lockmassRefiner ([lockmass](differences/filters-lockmass.md)) | Waters lockmass correction with a reference m/z | as Waters above |
| mzXML writer ([mzxml](differences/mzxml.md)) | zstd and numpress compression (pwiz writes unreadable mzXML) | none: deliberate |
| mz5/mzMLb ([hdf5](differences/hdf5.md)) | mz5 writer: m/z and intensity (or time and intensity) arrays of different lengths; mzMLb reader: integer arrays with prediction or numpress | none: pwiz writes a corrupt mz5 index; pwiz's reading of such mzMLb is undefined (pwiz never writes it) |
| mz5 output without feature `hdf5-c-write` ([hdf5](differences/hdf5.md)) | `--mz5` | build with `--features hdf5-c-write` (release binaries have it) |

## Per-area files

[cli](differences/cli.md), [convert](differences/convert.md), [diff](differences/diff.md), [model](differences/model.md), [numcodec](differences/numcodec.md), [mzml-read](differences/mzml-read.md), [mzml-write](differences/mzml-write.md), [mzxml](differences/mzxml.md), [mgf](differences/mgf.md), [ms12](differences/ms12.md), [text](differences/text.md), [hdf5](differences/hdf5.md), [mzPeak (extra, not in pwiz)](differences/mzpeak.md), [filters](differences/filters.md), [filters-f1](differences/filters-f1.md), [filters-f2](differences/filters-f2.md), [filters-f4](differences/filters-f4.md), [peakPicking](differences/filters-peakpicking.md), [precursor](differences/filters-precursor.md), [turbocharger](differences/filters-turbo.md), [demux](differences/filters-demux.md), [diaUmpire](differences/filters-diaumpire.md), [lockmass](differences/filters-lockmass.md), [mzRefiner](differences/filters-mzrefiner.md), [thermo](differences/reader-thermo.md), [bruker](differences/reader-bruker.md), [bruker-baf](differences/reader-bruker-baf.md), [waters](differences/reader-waters.md), [sciex](differences/reader-sciex.md), [agilent](differences/reader-agilent.md), [shimadzu](differences/reader-shimadzu.md), [matrix cells (generated)](differences/matrix-cells.md).
