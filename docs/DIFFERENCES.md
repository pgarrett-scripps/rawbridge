# Differences from msconvert 3.0.26121 (ed8dc8a)

Every parity cell below tier C, with its cause, and every mode that fails closed.

- **Full cell list:** [differences/matrix-cells.md](differences/matrix-cells.md), generated from the last full matrix by `parity/parity report-differences MATRIX --out docs/differences/matrix-cells.md`. Regenerate it after every full run. A cell no rule explains appears there under "Unclassified".
- **Tiers:** C byte-exact, B canonical text, A semantic (the acceptance bar), E both fail identically, UB oracle undefined behaviour. Definitions are in [parity/README.md](../parity/README.md#tiers).
- **Detail:** each area keeps its measured differences in its own file under `differences/` (list at the end).

## Last full matrix

Matrix of 2026-12-20 (candidate `d40321bf034e`: `msconvert` built from ff4c35f with `msconvert-bin,hdf5-c-write,pwiz-zlib-bytes`, 1084 cells): 42 C, 821 B, 27 A, 106 E, 12 UB, 76 fail. Against the matrix of 2026-12-16/17 (42 C, 835 B, 48 A, 106 E, 12 UB, 41 fail): 37 cells moved down, all of them `peakPicking` cells on vendor input (21 A to fail: Bruker TDF/TSF/BAF and Shimadzu; 16 B to fail: Thermo FT), because every `peakPicking` now runs the local maximum picker instead of pwiz's vendor centroider (decision of 2026-12-19, [Vendor peak picking](#vendor-peak-picking)). 19 `peakPicking` cells that failed closed (Thermo LTQ Velos and IT-HCD-SPS, Waters MSe and DDA, Bruker BAF) now convert and differ for the same reason, and the 4 Waters HDMSe `peakPicking` cells now fail closed (F2). The 2 IT-HCD-SPS conversion cells moved from fail to B (turbo scans read since 2026-12-19). No cell got worse for any other reason.

**zlib bytes.** The matrix candidate is built with `pwiz-zlib-bytes` (C zlib), as release binaries are. Since branch `rb/c-features`, `rawbridge-cli` (crates/app) enables flate2's C zlib backend only with its cargo feature `pwiz-zlib-bytes` (off by default, on in release binaries and in the parity harness build). With it, `rawbridge` and `msconvert` (`--features msconvert-bin`) reproduce pwiz's zlib streams byte for byte and zlib cells reach B/C. Without it (a plain `cargo install rawbridge-cli`, rawbridge_msdata::numcodec alone, the fuzz targets) flate2 uses zlib-rs, whose streams differ from pwiz (same values; `encodedLength` differs), so those cells are tier A. The CI mini parity test masks zlib payloads for this reason.

## Causes below tier C

| Cause | Tier | Cells | Why | Detail |
| --- | --- | --- | --- | --- |
| Input location | B | 773 | `sourceFile/@location` names the input directory: `file:///Z:\in` under the oracle's Wine, the real directory natively. Index offsets and checksums shift with it. Everything else is byte-identical, zlib streams included. | [parity README](../parity/README.md#tiers) |
| `CreationDate` header | B | 48 | MS1/MS2/CMS1/CMS2 headers hold the conversion time. | [ms12](differences/ms12.md) |
| Array values, last bits | A | 15 | Vendor calibration arithmetic is reconstructed, not ported, so some m/z or intensity values differ in the last bits (for example 1464.872770320205 vs 1464.8727703202057). Payloads and `encodedLength` change with them. Within the fixture tolerance. | [thermo](differences/reader-thermo.md), [bruker](differences/reader-bruker.md), [bruker-baf](differences/reader-bruker-baf.md), [waters](differences/reader-waters.md), [agilent](differences/reader-agilent.md), [shimadzu](differences/reader-shimadzu.md) |
| Metadata value, last digit | A | 12 | A float metadata value (CCS, ion mobility limits, lowest observed m/z, msprefix score) prints with a different last digit (1-4 ulp). | [bruker](differences/reader-bruker.md), [thermo](differences/reader-thermo.md), [precursor](differences/filters-precursor.md) |
| Oracle error reproduced | E | 106 | The oracle exits non-zero without output; the candidate gives the same exit code and stderr. A pass. | [parity README](../parity/README.md#tiers) |
| Oracle undefined behaviour | UB | 12 | The oracle crashes or writes uninitialised memory (turbocharger divide by zero, MS2Denoise on ion mobility data, zeroSamples `addMissing` heap reads, demux `overlap_only` on MSX). The candidate fails cleanly. | [fixtures.toml](../parity/fixtures.toml), [demux](differences/filters-demux.md) |
| `peakPicking` on vendor input | fail | 64 | In this matrix every form of `peakPicking` ran the local maximum picker. Since 2026-12-21 `peakPicking vendor` returns stored centroids: rerun of the 68 vendor cells, 15 B, 15 A, 38 fail (17 are `peakPicking true`, open by design; 3 diaPASEF `WindowGroup`; 18 have no stored centroids: Thermo ion trap, Bruker BAF, Waters). | [Vendor peak picking](#vendor-peak-picking) |
| Thermo: fails closed on source CID | fail | 2 | Source CID energy was refused in the matrix build. Read since branch `rb/thermo-round2` (source fragmentation value of the scan event), not yet re-measured in a full matrix. | [thermo](differences/reader-thermo.md) |
| Thermo: non-MS controller chromatograms | fail | 4 | The matrix build read only the MS controller, so `Pump Pressure` chromatograms were missing. Written since branch `rb/thermo-round2` (qehf-dda and lumos-dda tier A), not yet re-measured in a full matrix. | [thermo](differences/reader-thermo.md) |
| Waters HDMSe: picking on drift spectra | fail | 4 | Drift-bin m/z differ by up to 2e-7 relative, so local maximum picking differs. In this matrix any `peakPicking` on profile drift-bin data failed closed (F2); since 2026-12-20 it runs the open local maximum picker (one open picker for every vendor) and the picked peaks differ from pwiz on some spectra, not yet re-measured in a full matrix. | [waters](differences/reader-waters.md) |
| Bruker diaPASEF: `WindowGroup` last digit | fail | 2 | 1 of 64 numbers in a text userParam differs by 1 ulp. Spectra match. (The 4 diaPASEF `peakPicking` cells are counted under `peakPicking`.) | [bruker](differences/reader-bruker.md) |

## Vendor peak picking

**Decision (2026-12-21): `peakPicking vendor` returns the centroids stored in the file.** It replaces
the decision of 2026-12-19 (one open picker, no vendor picking) for the spelling `vendor` only.
`peakPicking true`, `false`, a bare `peakPicking` and the library setting `peak_picking.enabled` run
the open local maximum picker on every file, as before (pwiz uses the vendor DLL for `true` and bare).

pwiz's `peakPicking vendor` calls the vendor DLLs. rawbridge has none, so it can only return
centroids that the instrument software wrote to the file. An algorithm inside a vendor SDK is not
"stored" and is not imitated.

| Vendor | Centroids | `peakPicking vendor` | Evidence (msconvert 3.0.26121) |
| --- | --- | --- | --- |
| Thermo, FT scans | stored: the centroid list beside the profile | returns them | tier B: bsa-ft-hcd, bsa-ft-etd, ft-hcd-msx, isolation-offset, source-cid |
| Thermo, ion-trap profile scans | not stored (RawFileReader computes them) | open picker, warning | below tier A: it-hcd-sps, ltqvelos |
| Bruker TDF | stored: the file holds only centroids | returns them | tier A: pasef-6frames, prm-pasef; diapasef differs only in one `WindowGroup` digit, as without picking |
| Bruker TSF | stored: line spectra (`HasLineSpectra`) | returns them; open picker, warning if the file has none | tier A: tsf-urine-neg, tsf-maldi |
| Shimadzu Q-TOF | stored: `Centroid Data` | returns them | tier A: qtof-neg |
| Agilent TOF and Q-TOF | stored: the peak list in `MSPeak.bin` | returns them; an empty list stays empty, as in pwiz | tier A or B: 3T3-L1_LD, PXD073416 (G6230B TOF), MTBLS1334 targeted MS/MS, MTBLS8088 all-ions |
| Agilent triple quadrupole, ion mobility | not stored for profile scans | open picker, warning (pwiz also falls back on triple quadrupole) | not in the matrix |
| Bruker BAF | not available: reading the line spectra is unverified | open picker, warning | below tier A: baf-csi |
| Waters | not stored (MassLynx computes them) | open picker, warning | below tier A: mse-short, dda-isolationwindow, hdmse-short |
| SCIEX | not available: unverified | open picker, warning | no cell |

- **What is recorded.** The processing method names what ran: the vendor's name as pwiz writes it
  (`Thermo/Xcalibur peak picking`), or `local maximum peak picker`. If only some of the selected
  profile spectra have stored centroids, it names both, stderr says so, and each open-picked spectrum
  has the userParam `peak picker` = `local maximum peak picker`. Formats without a place for it (MGF,
  MS2) keep only the stderr line.
- **Without stored centroids** stderr says `no stored vendor centroids available to this filter; using local maximum
  peak picker`, once.
- **Filter order.** As in pwiz, `peakPicking vendor` has to be the first filter. After another filter
  it runs the open picker, with the warning.
- **Lock mass.** `peakPicking vendor` after `lockmassRefiner` (pwiz's mode 8) runs the open picker.

Waters drift-bin (ion mobility) and SONAR-block profile spectra run the open picker too (since
2026-12-20; before, they failed closed): their m/z differ from MassLynx by up to 2e-7 relative, so
some picked peaks differ from pwiz's even where pwiz uses its own local maximum picker
([waters](differences/reader-waters.md)).

The default open picker was chosen on one file (2026-12-19): PXD007058
`SF_200217_pPeptideLibrary_pool1_HCDOT_rep1.raw` (Orbitrap HCD, profile MS1 and 3097 profile
MS2), converted with `msLevel=1-` and searched with sage 0.14.6 against human Swiss-Prot (20420
entries, reversed decoys; trypsin, 2 missed cleavages, carbamidomethyl C, phospho STY variable,
10 ppm precursor, 20 ppm fragment). Summary: `~/.cache/msconvert-rs/pp-compare/summary.txt`.

| Picker | PSMs at 1% FDR | Peptides (incl. modified forms) | Conversion (s) | mzML (MB) |
| --- | ---: | ---: | ---: | ---: |
| local maximum (`peakPicking true`) | 113 | 68 | 14.3 | 201 |
| CWT (`peakPicking cwt`, snr 1, peakSpace 0.1) | 0 | 0 | 88.7 | 59 |
| stored Thermo centroids (`peakPicking vendor`) | 117 | 68 | 2.9 | 60 |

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
per reader are in the linked file. One case does not fail: `peakPicking vendor` runs the local maximum picker
where the file stores no centroids, with one warning on stderr ([Vendor peak picking](#vendor-peak-picking)).

| Reader or filter | Fails closed on | Unlocked by |
| --- | --- | --- |
| Thermo RAW ([thermo](differences/reader-thermo.md)) | source CID without a decoded source fragmentation value, or with FAIMS, `r`, `w` or `sa`; SRM except on TSQ Altis (RAW 66, Xcalibur 3.4.3268.22) and TSQ Quantum (RAW 63, Xcalibur 1.4) in positive polarity, and SRM scans without Q3 ranges; CRM, Q1 and Q3 scan types; TSQ flat-peak data of any other scan type; neutral loss, neutral gain and parent scans; MSn above MS2 without SPS in RAW format 65 (formats 64 and 66 read); wideband activation together with `t`, `cv=` or `sa`; lock mass on any scan but full MS1; msx MS1 scans that are neither SIM nor Full; SIM chromatograms of SIM scans above MS1, of files with SIM scans of both polarities, or whose filter string order differs from their m/z order; controller type 1, UV-labelled or flagged analog controllers, analog chromatograms from table types 2 and 4 in one file, PDA packets unlike the verified one; RAW versions other than 64-66 (63 only for TSQ Quantum SRM in the verified layout); analyzer, activation and reaction codes not seen with oracle output | oracle fixtures for each mode. Read since 2026-12-19: turbo and rapid ion-trap scans, MS3 without SPS on RAW 66, EThcD/ETciD, `--simAsSpectra`, SIM ranges shared by two filters, FAIMS DDA, wideband activation (`d w`, PXD022452). Read since round 2 (`rb/thermo-round2`): source CID, PDA, pump pressure and CAD chromatograms, lock mass, msx full MS1, FAIMS with `sa` or `r`, wideband with `r`, negative SIM chromatograms. Read since 2026-12-21 (PR #33): TSQ SRM chromatograms and `--srmAsSpectra` (TSQ Altis, TSQ Quantum, positive), FAIMS with turbo (`t`) |
| Bruker TDF/TSF ([bruker](differences/reader-bruker.md)) | TDF MsMsType other than 0, 2, 8, 9, 10 and TDF schema major version above 3 (the SDK fails on both too); TSF profile spectra with no nonzero sample; frames whose `NumScans` scans reach past the end of `analysis.tdf_bin`; TSF MsMsType other than 0 and 2; InstrumentFamily other than timsTOF (9); unmapped source codes and trace units; prm-PASEF and whole diaPASEF frames (Synchro-PASEF, `--passEntireDiaPasefFrame`, also on ordinary diaPASEF) on any instrument, writer, polarity or scan mode other than the run that verified them (timsTOF Pro 2.0.18.0 prm-PASEF, impacTEM-pt 3.0.21 Synchro-PASEF) | oracle fixtures for each mode. Read since 2026-12-19: frames with no peaks; since 2026-12-20 (PR #48): whole diaPASEF frames (Synchro-PASEF), `sortAndJitter`, prm-PASEF, overlapping windows, MS/MS frames without isolation rows |
| Bruker BAF ([bruker-baf](differences/reader-bruker-baf.md)) | writer and instrument pairs other than `BCC4_3_72_0` apex, `AIDA5.2.0.3` maXis/impact/compact, `AIDA4.7.374.0` maXis, `BCC4_4_4_8` micrOTOF-Q and `AIDA4.7.436.6` solariX (so micrOTOF without -Q, amaZon, other versions); negative polarity except on `AIDA5.2.0.3` maXis/impact/compact and the solariX, positive polarity on solariX models other than the solariX XR; packed profile marker 0xEE77 except on maXis/impact/compact (`AIDA5.2.0.3`, `AIDA4.7.374.0`) and 0xBCA2 except on the micrOTOF-Q (`BCC4_4_4_8`); spectra with no data block except on `AIDA4.7.374.0` maXis; FT-ICR TOF calibrations; FT-ICR MS/MS except positive MS2 with one precursor on the solariX XR (`AIDA4.7.436.6`); Q-TOF calibration kinds other than 3 and 10, MS3, fragmentation other than CID (ETD); BAF+U2 whose `.u2` does not start with `#BFALCCHROM#` (deliberate: pwiz writes nothing from the `.u2`, so only its header is checked); YEP, FID and U2 alone (no open decoder) | oracle fixtures; open YEP, FID and U2 decoders. Read since 2026-12-19: maXis, compact and impact II Q-TOF DDA. Read since round 2 (`rb/baf-round2-land`): maXis negative (MTBLS7727), maXis 4G (PXD013039), micrOTOF-Q II (MTBLS2), solariX 2xR (MTBLS14041), solariX XR MS/MS (PXD048811, PR #35) |
| Waters ([waters](differences/reader-waters.md)) | `--ddaProcessing` on SONAR data and on acquisitions without a TOF MS/MS function (HDMSe, MSe: pwiz fails too), on function types other than 0, 16, 18 and on unverified `_dda.inf` shapes; `lockmassRefiner` with a reference m/z; SIR functions with more than one channel; positive-ion SIR (code 1) and MS2 (code 11) functions (the only oracle, MTBLS209 QC10, is negative-ion); MRM functions with more than 32 transitions; `--reportSonarBins` | MassLynx lockmass reconstruction (no open source); oracle fixtures. `--ddaProcessing` on DDA without ion mobility reads and matches pwiz's references. Read since 2026-12-20: `--ignoreCalibrationScans` with a lock mass function (equal to pwiz on PXD026505 and PXD084819); `peakPicking` on profile drift-bin and SONAR-block spectra (open local maximum picker, differs from pwiz on some spectra). Read since round 2 (2026-12-21): negative-ion SIR functions with one channel and MS2 quadrupole functions (code 11) (public MTBLS209 QC10), `--srmAsSpectra` on MRM (QC10, 160109) and `--ddaProcessing` on ion-mobility DDA (HDDDA), equal to pwiz 3.0.26121 |
| SCIEX ([sciex](differences/reader-sciex.md)) | `.wiff2` (encrypted); `.wiff` without `.wiff.scan`; files of several acquisition methods whose `SampleTable` is not the verified layout; QTRAP scans other than MRM, MRM-triggered EPI, single Q1 / product ion scans, and precursor ion / neutral loss methods (Q3, EMS, ER, SIM; EPI on the 4000 QTRAP); Q1, product ion, precursor ion and neutral loss scans in positive polarity or on instruments other than the QTRAP 5500; precursor ion / neutral loss scans mixed with other scan types; `--srmAsSpectra` on several MRM experiments or on MRM-triggered EPI; scheduled MRM without stored windows; DynaMRM; more than one period; TOF polarity switching; TOF not written by Analyst TF or SCIEX OS; EPI after scheduled MRM or more than one EPI experiment; several MRM experiments not all scheduled; `--srmAsSpectra` on negative MRM; instruments other than 4000 QTRAP, QTRAP 5500/6500/6500+, TripleTOF 5600/5600+/6600 and ZenoTOF 7600 | `.wiff2`: none (encryption). Others: oracle fixtures. Read: MRM (QTRAP) in either polarity, one or several experiments (polarity switching), unscheduled or scheduled with stored windows, `--srmAsSpectra` on one experiment; MRM-triggered EPI on QTRAP 5500/6500+ (m/z within 0.002 of pwiz); files of several acquisition methods (per-sample methods); Q1 and product ion scans, and precursor ion / neutral loss methods (negative, PR #40), on the QTRAP 5500; SWATH in either polarity (ZenoTOF 7600 under SCIEX OS, TripleTOF 5600/6600 under Analyst TF, fixed or rolling CE); IDA/DDA TOF in either polarity (TripleTOF 5600+ and 6600, ZenoTOF 7600), with no precursor charge, as pwiz |
| Agilent ([agilent](differences/reader-agilent.md)) | SIM scans (no public LC/MS SIM file found); ion mobility other than positive sample frames with a single gate, no demultiplexing and a single trap from the verified 6560 instruments and writers, targeted IM-MS/MS, and device signals or DAD spectra next to ion-mobility data; Chip-cube files without MSPeak.bin (pwiz fails too); one-point MRM spectra of zero intensity with `--srmAsSpectra` (pwiz reads past the array); TOF scan types other than MS1 (none public); Q-TOF records with a profile block but no MSProfile.bin (no public file found); MS/MS precursors 9.89-10.09 ppm apart; scan types other than MS1, MRM, product ion and neutral loss; device signals other than DAD, VWD and pump pressure and flow (no public FLD, ELSD, MWD or ADC file found); DAD curves other than detector signals, and DAD next to pump signals, except on the G6546A written by 11.0.221.1 | oracle fixtures for each mode. Read since 2026-12-19: TOF profiles with MSMassCal.bin (G6230B) and Q-TOF DDA centroid-only files (6550); since 2026-12-20: 6560 ion mobility (drift scans and combined frames, all-ions frames), Q-TOF All Ions and Targeted MS/MS, 6545/6546, DAD with pump signals (G6546A; gate tested in PR #39) |
| Shimadzu ([shimadzu](differences/reader-shimadzu.md)) | IT-TOF (pwiz cannot read it either), GC-MS, PDA only; MS2 scans without a DDA record; MS levels above 2; SRM with srmAsSpectra (and so LCMS-8060RX files, which pwiz reads as spectra) or negative polarity; triple-quadrupole files without the LCMS-8050/8060 method storage | oracle fixtures. Read since 2026-12-19: DDA MS/MS and several scan events (LCMS-9030, positive and negative). Since 2026-12-20: single quadrupole (LCMS-2020, spectra equal, no TIC) and triple-quadrupole SRM chromatograms (LCMS-8050/8060, PR #49; stored intensities: 81-99.9% of points equal to pwiz, whose SDK changes some after a cycle-time change; own segment numbers). Files with MS2 scans get no TIC chromatogram (warning on stderr), and charge is missing where pwiz reports one (13 of 484 and 194 of 3645 MS2 scans) |
| demultiplex ([demux](differences/filters-demux.md)) | `optimization=overlap_only` on MSX data (pwiz reads outside its matrix) | none: pwiz output is undefined |
| diaUmpire ([diaumpire](differences/filters-diaumpire.md)) | `ExportPrecursorPeak`/`ExportFragmentPeak`; params without `WindowType`; windows with no peak curves | none: pwiz behaviour undefined or hangs |
| mzRefiner ([mzrefiner](differences/filters-mzrefiner.md)) | gzip-compressed identification files; protXML | reader support in a later unit |
| lockmassRefiner ([lockmass](differences/filters-lockmass.md)) | Waters lockmass correction with a reference m/z | as Waters above |
| mzXML writer ([mzxml](differences/mzxml.md)) | zstd and numpress compression (pwiz writes unreadable mzXML) | none: deliberate |
| mz5/mzMLb ([hdf5](differences/hdf5.md)) | mz5 writer: m/z and intensity (or time and intensity) arrays of different lengths; mzMLb reader: integer arrays with prediction or numpress | none: pwiz writes a corrupt mz5 index; pwiz's reading of such mzMLb is undefined (pwiz never writes it) |
| mz5 output without feature `hdf5-c-write` ([hdf5](differences/hdf5.md)) | `--mz5` | build with `--features hdf5-c-write` (release binaries have it) |

## Per-area files

[cli](differences/cli.md), [convert](differences/convert.md), [diff](differences/diff.md), [model](differences/model.md), [numcodec](differences/numcodec.md), [mzml-read](differences/mzml-read.md), [mzml-write](differences/mzml-write.md), [mzxml](differences/mzxml.md), [mgf](differences/mgf.md), [ms12](differences/ms12.md), [text](differences/text.md), [hdf5](differences/hdf5.md), [mzPeak (extra, not in pwiz)](differences/mzpeak.md), [filters](differences/filters.md), [filters-f1](differences/filters-f1.md), [filters-f2](differences/filters-f2.md), [filters-f4](differences/filters-f4.md), [peakPicking](differences/filters-peakpicking.md), [precursor](differences/filters-precursor.md), [turbocharger](differences/filters-turbo.md), [demux](differences/filters-demux.md), [diaUmpire](differences/filters-diaumpire.md), [lockmass](differences/filters-lockmass.md), [mzRefiner](differences/filters-mzrefiner.md), [thermo](differences/reader-thermo.md), [bruker](differences/reader-bruker.md), [bruker-baf](differences/reader-bruker-baf.md), [waters](differences/reader-waters.md), [sciex](differences/reader-sciex.md), [agilent](differences/reader-agilent.md), [shimadzu](differences/reader-shimadzu.md), [matrix cells (generated)](differences/matrix-cells.md).
