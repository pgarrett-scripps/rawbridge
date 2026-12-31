# Differences from msconvert 3.0.26121 (ed8dc8a)

Every parity cell below tier C, with its cause, and every mode that fails closed.

- **Full cell list:** [differences/matrix-cells.md](differences/matrix-cells.md), generated from the last full matrix by `parity/parity report-differences MATRIX --out docs/differences/matrix-cells.md`. Regenerate it after every full run. A cell no rule explains appears there under "Unclassified".
- **Tiers:** C byte-exact, B canonical text, A semantic (the acceptance bar), E both fail identically, UB oracle undefined behaviour. Definitions are in [parity/README.md](../parity/README.md#tiers).
- **Detail:** each area keeps its measured differences in its own file under `differences/` (list at the end).

## Last full matrix

Matrix of 2026-12-23 (candidate `614633d8a95f`: `msconvert` built from cc794958 with `msconvert-bin,hdf5-c-write,pwiz-zlib-bytes`, 1110 cells): 42 C, 852 B, 63 A, 106 E, 12 UB, 35 fail. Against the matrix of 2026-12-21 (bda14226, 1088 cells: 42 C, 839 B, 49 A, 106 E, 12 UB, 40 fail): 5 diaPASEF cells moved from fail to A or B, because 1/K0 now equals pwiz's in every bit; 22 new cells pass (12 Mobilion, 10 UIMF); no cell got worse. All 35 failing cells use `peakPicking`.

**zlib bytes.** The matrix candidate is built with `pwiz-zlib-bytes` (C zlib), as release binaries are. Since branch `rb/c-features`, `rawbridge-cli` (crates/app) enables flate2's C zlib backend only with its cargo feature `pwiz-zlib-bytes` (off by default, on in release binaries and in the parity harness build). With it, `rawbridge` and `msconvert` (`--features msconvert-bin`) reproduce pwiz's zlib streams byte for byte and zlib cells reach B/C. Without it (a plain `cargo install rawbridge-cli`, rawbridge_msdata::numcodec alone, the fuzz targets) flate2 uses zlib-rs, whose streams differ from pwiz (same values; `encodedLength` differs), so those cells are tier A. The CI mini parity test masks zlib payloads for this reason.

## Causes below tier C

| Cause | Tier | Cells | Why | Detail |
| --- | --- | --- | --- | --- |
| Input location | B | 804 | `sourceFile/@location` names the input directory: `file:///Z:\in` under the oracle's Wine, the real directory natively. Index offsets and checksums shift with it. Everything else is byte-identical, zlib streams included. | [parity README](../parity/README.md#tiers) |
| `CreationDate` header | B | 48 | MS1/MS2/CMS1/CMS2 headers hold the conversion time. | [ms12](differences/ms12.md) |
| Array values, last bits | A | 47 | Vendor calibration arithmetic is reconstructed, not ported, so some m/z or intensity values differ in the last bits (for example 1464.872770320205 vs 1464.8727703202057). Payloads and `encodedLength` change with them. Within the fixture tolerance. | [thermo](differences/reader-thermo.md), [bruker](differences/reader-bruker.md), [bruker-baf](differences/reader-bruker-baf.md), [waters](differences/reader-waters.md), [agilent](differences/reader-agilent.md), [shimadzu](differences/reader-shimadzu.md), [mobilion](differences/reader-mobilion.md) |
| Metadata value, last digit | A | 16 | A float metadata value (CCS, ion mobility limits, lowest observed m/z, msprefix score) prints with a different last digit (1-4 ulp). | [bruker](differences/reader-bruker.md), [thermo](differences/reader-thermo.md), [precursor](differences/filters-precursor.md) |
| Oracle error reproduced | E | 106 | The oracle exits non-zero without output; the candidate gives the same exit code and stderr. A pass. | [parity README](../parity/README.md#tiers) |
| Oracle undefined behaviour | UB | 12 | The oracle crashes or writes uninitialised memory (turbocharger divide by zero, MS2Denoise on ion mobility data, zeroSamples `addMissing` heap reads, demux `overlap_only` on MSX). The candidate fails cleanly. | [fixtures.toml](../parity/fixtures.toml), [demux](differences/filters-demux.md) |
| `peakPicking` on vendor input | fail | 31 | The open local maximum picker ran where pwiz used a vendor algorithm: `peakPicking true` (open by design) and `peakPicking vendor` on files without stored centroids (Thermo ion trap, Bruker BAF, Waters). | [Vendor peak picking](#vendor-peak-picking) |
| Thermo profile calibration | none in `convert`; library default | - | msconvert gives many profile scans the m/z calibration of an earlier scan whose coefficients are within 0.01. `rawbridge convert` does the same, bit for bit. The library uses the scan's own, which is the correct one, unless `thermo.profile_calibration = "msconvert"`. The difference is up to 2.1e-4 ppm on Orbitraps, 1.8e-3 ppm on an LTQ FT. | [thermo](differences/reader-thermo.md#profile-calibration) |
| Thermo precursors of MS3 and higher, UVPD, EThcD and ETciD | none in `convert`; library default | - | The library gives one precursor, the ion of the last stage; msconvert also lists the earlier stages (in MSV000081157 two "CID 0 eV" steps that only isolated the ion again) and every SPS mass. UVPD is ultraviolet photodissociation in the library, as the files state, and "photodissociation" in msconvert. msconvert writes the supplemental step of EThcD and ETciD twice, once as a plain HCD or CID. | [thermo](differences/reader-thermo.md#where-the-librarys-thermo-defaults-differ-from-msconvert) |
| Agilent electrospray sources | none in `convert`; library | - | msconvert writes microelectrospray for every electrospray source (`IonMode` 64) and nanoelectrospray for a Jet Stream source (2048), and so does `rawbridge convert`. The file states no more than electrospray: `RunInfo` gives electrospray ionization (MS:1000073) for both. | [agilent](differences/reader-agilent.md) |
| Thermo profile chunk before the first bin | not a cell | - | rawbridge keeps the m/z of a profile chunk that starts before the scan's first bin; pwiz moves the chunk up to bin 1. MSV000092002 `IL22-Fc SA8 DIA-PTCR.raw`: scan 20 apex 2003.220 here, 2010.167 in pwiz, stored centroid 2003.302; scan 29 apex 2018.512 here, 2027.105 in pwiz, stored centroid 2018.511. | [thermo](differences/reader-thermo.md) |
| Waters HDMSe: picking on drift spectra | fail | 4 | Drift-bin m/z differ by a few single-precision steps (up to 3 seen, less than 3.6e-7 relative), so the local maximum picker, which both programs use here, gives other zero-intensity points around the peaks on some spectra; the peaks of HDMSe_Short are the same. | [waters](differences/reader-waters.md) |
| Waters function without data | not a cell | - | Deliberate (2026-12-24): when a function has no scans, or only scans without points, rawbridge reads the rest of the run; a function without scans gives a warning. msconvert fails on the whole run ("Invalid Function Number", "Generic Error"). | [waters](differences/reader-waters.md#parts-the-spectra-do-not-need) |

## Vendor peak picking

**Decision (2026-12-21): `peakPicking vendor` returns the centroids stored in the file.** It replaces
the decision of 2026-12-19 (one open picker, no vendor picking) for the spelling `vendor` only.
`peakPicking true`, `false`, a bare `peakPicking` and the library setting `peak_picking.enabled` run
the open local maximum picker on every file, as before (pwiz uses the vendor DLL for `true` and bare).
One exception in the library: a Thermo scan with stored centroids returns those, and only scans without them are
picked (`thermo.centroid = true`, the default).

pwiz's `peakPicking vendor` calls the vendor DLLs. rawbridge has none, so it can only return
centroids that the instrument software wrote to the file. An algorithm inside a vendor SDK is not
"stored" and is not imitated.

| Vendor | Centroids | `peakPicking vendor` | Evidence (msconvert 3.0.26121) |
| --- | --- | --- | --- |
| Thermo, FT scans | stored: the centroid list beside the profile | returns them | tier B: bsa-ft-hcd, bsa-ft-etd, ft-hcd-msx, isolation-offset, source-cid |
| Thermo, ion-trap profile scans | not stored (RawFileReader computes them) | open picker, warning | below tier A: it-hcd-sps, ltqvelos |
| Bruker TDF | stored: the file holds only centroids | returns them | tier A: pasef-6frames, prm-pasef, diapasef |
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
2026-12-20; before, they failed closed): their m/z differ from MassLynx by a few single-precision steps (up to 3 seen, less than 3.6e-7 relative), so
picked spectra can differ from pwiz's, although pwiz uses its own local maximum picker there; one warning says so
([waters](differences/reader-waters.md)).

The default open picker was chosen on one small file (2026-12-19): PXD007058
`SF_200217_pPeptideLibrary_pool1_HCDOT_rep1.raw` (Orbitrap HCD of a synthetic phosphopeptide library,
3097 profile MS2 spectra), converted with `msLevel=1-` and searched with sage 0.14.6 against human
Swiss-Prot (20420 entries, reversed decoys; trypsin, 2 missed cleavages, carbamidomethyl C, phospho
STY variable, 10 ppm precursor, 20 ppm fragment).

| Picker | Target PSMs before the first decoy | PSMs at 1% FDR | Conversion (s) | mzML (MB) |
| --- | ---: | ---: | ---: | ---: |
| local maximum (`peakPicking true`) | 113 | 113 | 14.3 | 201 |
| CWT (`peakPicking cwt`, snr 1, peakSpace 0.1) | 83 | 0 | 88.7 | 59 |
| stored Thermo centroids (`peakPicking vendor`) | 117 | 117 | 2.9 | 60 |

The first column is the one to compare. The 0 for CWT does not mean that it finds nothing: only about
100 spectra of this file can be identified, and sage's q-value is (decoys + 1) / targets, so no PSM
reaches 1% with fewer than 100 targets before the first decoy. CWT had 83. Conversions ran side by
side on a busy machine: the times are indicative.

One file; a wider comparison may revisit the choice.

An opt-in picker that pwiz does not have, `peakPicking gaussian` (fitted m/z), is described in [peakPicking](differences/filters-peakpicking.md#gaussian-fit-picker-extension).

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

## Read with a warning

Since 2026-12-24 a run is not refused for something its spectra do not need: an LC or detector trace, a label
(ion source, serial number, instrument or software name), a date, a frame count. It is left out, and one warning per
cause names it, on stderr and in the library's `ReadReport.notes`. Output may then lack a chromatogram or a term that
msconvert writes. A trace that fails only while it is written keeps its place, without points and with the user
parameter `unreadable chromatogram`. In a file of several samples, one that cannot be read is reported and the others are
converted, as msconvert does. Each reader's file lists its cases under "Read with a warning".

## Known unsupported (fails closed)

Each of these fails with an error naming the mode; none writes unverified output. Detail and the full list
per reader are in the linked file. One case does not fail: `peakPicking vendor` runs the local maximum picker
where the file stores no centroids, with one warning on stderr ([Vendor peak picking](#vendor-peak-picking)).

| Reader or filter | Fails closed on | Unlocked by |
| --- | --- | --- |
| Thermo RAW ([thermo](differences/reader-thermo.md)) | source CID without a decoded source fragmentation value; SRM scans without Q3 ranges; CRM, Q1 and Q3 scan types; TSQ flat-peak data of any other scan type; neutral loss, neutral gain and parent scans; MSn above MS2 without SPS in RAW format 65 (formats 64 and 66 read); msx MS1 scans that are neither SIM nor Full; ETD in formats 57 to 62, LCQ files other than from an LCQ Deca XP, and other formats below 64; analyzer, activation and reaction codes not seen with oracle output | oracle fixtures for each mode. Read since 2026-12-19: turbo and rapid ion-trap scans, MS3 without SPS on RAW 66, EThcD/ETciD, `--simAsSpectra`, SIM ranges shared by two filters, FAIMS DDA, wideband activation (`d w`, PXD022452). Read since round 2 (`rb/thermo-round2`): source CID, PDA, pump pressure and CAD chromatograms, lock mass, msx full MS1, FAIMS with `sa` or `r`, wideband with `r`, negative SIM chromatograms. Read since 2026-12-21 (PR #33): TSQ SRM chromatograms and `--srmAsSpectra` (TSQ Altis, TSQ Quantum, positive), FAIMS with turbo (`t`). SRM in both polarities is read (TSQ Altis). Read since round 4: SRM on TSQ Altis Plus and Quantiva, UVPD, proton transfer, UV and unlabelled pump channels, RAW formats 57 to 63 (LTQ, LTQ XL, LTQ Velos, LTQ FT, LTQ FT Ultra, LTQ Orbitrap, Orbitrap Discovery and XL) |
| Bruker TDF/TSF ([bruker](differences/reader-bruker.md)) | TDF MsMsType other than 0, 2, 8, 9, 10 and TDF schema major version above 3 (the SDK fails on both too); TSF profile spectra with no nonzero sample; frames whose `NumScans` scans reach past the end of `analysis.tdf_bin`; TSF MsMsType other than 0 and 2 | oracle fixtures for each mode. Read since 2026-12-19: frames with no peaks; since 2026-12-20 (PR #48): whole diaPASEF frames (Synchro-PASEF), `sortAndJitter`, prm-PASEF, overlapping windows, MS/MS frames without isolation rows |
| Bruker BAF ([bruker-baf](differences/reader-bruker-baf.md)) | FT-ICR writer, instrument and polarity combinations outside the table in [bruker-baf](differences/reader-bruker-baf.md#metadata-gate); Q-TOF and timsTOF runs of writers outside it that do not confirm their own decoding (the others are read with a warning); amaZon; FT-ICR MS/MS except positive MS2 with one precursor on solariX; Q-TOF calibration kinds other than 3 and 10, MS3; YEP, FID and U2 alone (no open decoder) | oracle fixtures; open YEP, FID and U2 decoders |
| Waters ([waters](differences/reader-waters.md)) | `--ddaProcessing` on SONAR data and on acquisitions without a TOF MS/MS function (HDMSe, MSe: pwiz fails too), on other mass spectrum functions than types 0, 16, 18; `lockmassRefiner` with a reference m/z on centroid, SONAR or MRM data, without a lock mass function, or with a weak lock mass peak; missing calibration of a TOF function or statistics of an MS/MS function (msconvert reads these with wrong values); `--reportSonarBins` | MassLynx lockmass reconstruction (no open source); oracle fixtures. `--ddaProcessing` on DDA without ion mobility reads and matches pwiz's references. Read since 2026-12-20: `--ignoreCalibrationScans` with a lock mass function (equal to pwiz on PXD026505 and PXD084819); `peakPicking` on profile drift-bin and SONAR-block spectra (open local maximum picker, differs from pwiz on some spectra). Read since round 2 (2026-12-21): negative-ion SIR functions with one channel and MS2 quadrupole functions (code 11) (public MTBLS209 QC10), `--srmAsSpectra` on MRM (QC10, 160109) and `--ddaProcessing` on ion-mobility DDA (HDDDA), equal to pwiz 3.0.26121. Read since 2026-12-24: every storage layout, positive-ion SIR and MS2 functions, SIR functions with several masses, and runs with missing or odd parts the spectra do not need, as pwiz 3.0.26121 reads changed copies of fixtures (no such public run was found) |
| SCIEX ([sciex](differences/reader-sciex.md)) | `.wiff2` (encrypted); `.wiff` that holds no scans, without `.wiff.scan`; files of several acquisition methods whose `SampleTable` counts other methods than there are; QTRAP scans other than MRM, MRM-triggered EPI, single Q1 / product ion scans, precursor ion / neutral loss methods, and EMS + ER + EPI on the 4000 QTRAP (Q3, SIM, other uses of EMS and ER); precursor ion / neutral loss scans mixed with other scan types; `--srmAsSpectra` on several MRM experiments or on MRM-triggered EPI; DynaMRM; more than one period, except of precursor ion / neutral loss scans; TOF polarity switching; EPI after scheduled MRM or more than one EPI experiment after MRM; several MRM experiments not all scheduled (except unscheduled ones after experiments scheduled by the method's windows); `--srmAsSpectra` on negative MRM. Left out with a warning, not refused: diode array data, an unreadable LC device, an implausible start time, an unknown isolation width; an instrument pwiz does not know is an error only without `--ignoreUnknownInstrumentError`, as in pwiz | `.wiff2`: none (encryption). Others: oracle fixtures. Read: MRM (QTRAP) in either polarity, one or several experiments (polarity switching), unscheduled or scheduled, `--srmAsSpectra` on one experiment; MRM-triggered EPI (QTRAP); EMS + ER + EPI; files of several acquisition methods (per-sample methods); Q1, product ion, precursor ion / neutral loss methods (either polarity; the last two over one or several periods); SWATH in either polarity (ZenoTOF 7600 under SCIEX OS, TripleTOF 5600/6600 under Analyst TF, fixed or rolling CE); IDA/DDA TOF in either polarity (QSTAR Elite, TripleTOF 5600+ and 6600, ZenoTOF 7600), with no precursor charge, as pwiz; TOF product ion scans of fixed precursors |
| Agilent ([agilent](differences/reader-agilent.md)) | SIM scans of both polarities or together with MRM; ion traps; ion mobility other than sample frames with a single trap, or demultiplexed in real time, all-ions frames without an energy, and targeted IM-MS/MS; directories without spectra (pwiz fails too); TOF scan types other than MS1 (none public); Q-TOF records with a profile block but no MSProfile.bin (no public file found); scan types other than MS1, MRM, product ion and neutral loss | oracle fixtures for each mode. Read since 2026-12-19: TOF profiles with MSMassCal.bin (G6230B) and Q-TOF DDA centroid-only files (6550); since 2026-12-20: 6560 ion mobility (drift scans and combined frames, all-ions frames), Q-TOF All Ions and Targeted MS/MS, 6545/6546, DAD with pump signals (G6546A; gate tested in PR #39) |
| Shimadzu ([shimadzu](differences/reader-shimadzu.md)) | IT-TOF (pwiz cannot read it either), GC-MS, PDA only; MS2 scans without a DDA record; MS levels above 2; SRM with srmAsSpectra (pwiz writes LCMS-8060RX files so; here they give chromatograms); triple-quadrupole scan modes other than full, SIM, product ion, precursor ion and neutral loss | oracle fixtures. Read since 2026-12-19: DDA MS/MS and several scan events (LCMS-9030, positive and negative). Since 2026-12-20: single quadrupole (LCMS-2020, spectra equal, no TIC) and triple-quadrupole SRM chromatograms (LCMS-8040/8050/8060; equal, with the SDK's smoothing). Since 2026-12-27: triple-quadrupole scans, equal except base peak and TIC of profiles (from the profile; warning). Files with MS2 scans get no TIC chromatogram (warning on stderr) |
| UIMF ([uimf](differences/reader-uimf.md)) | frame type 0 (pwiz fails too); no `Frame_Parameters` table (pwiz fails too); TOF intensity types other than ADC; pressures in units other than Torr | public files with these |
| Mobilion ([mobilion](differences/reader-mobilion.md)) | multiplexed frames; collision energies partly 0 in one frame; `cal-ms-polynomial` calibration; arrays other than 32-bit integers | public files with these |
| demultiplex ([demux](differences/filters-demux.md)) | `optimization=overlap_only` on MSX data (pwiz reads outside its matrix) | none: pwiz output is undefined |
| diaUmpire ([diaumpire](differences/filters-diaumpire.md)) | `ExportPrecursorPeak`/`ExportFragmentPeak`; params without `WindowType`; windows with no peak curves | none: pwiz behaviour undefined or hangs |
| mzRefiner ([mzrefiner](differences/filters-mzrefiner.md)) | gzip-compressed identification files; protXML | reader support in a later unit |
| lockmassRefiner ([lockmass](differences/filters-lockmass.md)) | Waters lockmass correction outside profile data | as Waters above |
| mzXML writer ([mzxml](differences/mzxml.md)) | zstd and numpress compression (pwiz writes unreadable mzXML) | none: deliberate |
| mz5/mzMLb ([hdf5](differences/hdf5.md)) | mz5 writer: m/z and intensity (or time and intensity) arrays of different lengths; mzMLb reader: integer arrays with prediction or numpress | none: pwiz writes a corrupt mz5 index; pwiz's reading of such mzMLb is undefined (pwiz never writes it) |
| mz5 output without feature `hdf5-c-write` ([hdf5](differences/hdf5.md)) | `--mz5` | build with `--features hdf5-c-write` (release binaries have it) |

## Per-area files

[cli](differences/cli.md), [convert](differences/convert.md), [diff](differences/diff.md), [model](differences/model.md), [numcodec](differences/numcodec.md), [mzml-read](differences/mzml-read.md), [mzml-write](differences/mzml-write.md), [mzxml](differences/mzxml.md), [mgf](differences/mgf.md), [ms12](differences/ms12.md), [text](differences/text.md), [hdf5](differences/hdf5.md), [mzPeak (extra, not in pwiz)](differences/mzpeak.md), [filters](differences/filters.md), [filters-f1](differences/filters-f1.md), [filters-f2](differences/filters-f2.md), [filters-f4](differences/filters-f4.md), [peakPicking](differences/filters-peakpicking.md), [precursor](differences/filters-precursor.md), [turbocharger](differences/filters-turbo.md), [demux](differences/filters-demux.md), [diaUmpire](differences/filters-diaumpire.md), [lockmass](differences/filters-lockmass.md), [mzRefiner](differences/filters-mzrefiner.md), [thermo](differences/reader-thermo.md), [bruker](differences/reader-bruker.md), [bruker-baf](differences/reader-bruker-baf.md), [waters](differences/reader-waters.md), [sciex](differences/reader-sciex.md), [agilent](differences/reader-agilent.md), [shimadzu](differences/reader-shimadzu.md), [mobilion](differences/reader-mobilion.md), [uimf](differences/reader-uimf.md), [pwiz on a read-only folder](differences/oracle-read-only.md), [matrix cells (generated)](differences/matrix-cells.md).
