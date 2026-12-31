# reader-agilent

Agilent MassHunter `.d` input (`crates/rawbridge/src/adapters/agilent`, package `rawbridge::adapters::agilent`).

pwiz reads MassHunter data through Agilent's MassHunter Data Access library (MHDAC). The clone decodes
`AcqData` with the open decoder OpenReadout `openreadout-agilent-ms` 0.4.0 (crates.io, MIT OR Apache-2.0,
https://github.com/openreadout/openreadout; its `dataset` and `layout` modules are documented as unstable, so
the version is pinned exactly). The pwiz glue (`Reader_Agilent::identify/read`, `fillInMetadata`,
`initializeInstrumentConfigurationPtrs`, `Reader_Agilent_Detail` translation tables, `SpectrumList_Agilent`,
`ChromatogramList_Agilent`) is ported line by line. Neither MHDAC nor pwiz's `vendor_api` wrapper was
consulted. What MHDAC reports beyond the decoder's values was reconstructed from oracle output of the pwiz
Agilent test data, and output is limited to what those fixtures verify; everything else fails closed with a
message naming the mode.

## Decoder choice

| Decoder | Result on the fixtures |
| --- | --- |
| OpenARaw `openaraw` 2.0.0 (Apache-2.0) | Opens none of the 8 non-ion-mobility fixtures: "Cannot determine record stride for payload len N" (it knows only the Q-TOF/QQQ strides 216/220/284; the fixtures are MSScan layouts 4 and 5). No DAD spectra, no device signals, no MRM Q1. |
| OpenReadout `openreadout-agilent-ms` 0.4.0 (MIT OR Apache-2.0) | Reads all of them through each file's own `MSScan.xsd`. TOF centroid m/z within 1.7e-16 relative of the oracle, quadrupole profiles and MRM point lists exact, DAD spectra and signals decoded. |

OpenReadout is used. One upstream-derived rule is ported rather than called: the quadrupole profile m/z grid
(`first + k * SamplingPeriod`, rounded to f32) follows `AgilentDataset::quad_profile`, because pwiz needs the
whole grid (zeros included) while the decoder returns it already trimmed.

## Oracle evidence

Fixtures: the parity fixture `pwiz-agilent-tof-dad` (pwiz checkout) and the `.d` directories of
`Reader_Agilent_Test.data.tar.bz2` (extracted to `~/.cache/msconvert-rs/fixtures/Reader_Agilent_Test.data`),
converted by the ed8dc8a oracle with a scratch manifest (cells default, `--32 --zlib --noindex`,
`--simAsSpectra`, `--srmAsSpectra`, `--filter "peakPicking vendor msLevel=1-"`):

| Fixture | Instrument, mode | default | 32-zlib-noindex | simAsSpectra | srmAsSpectra | peakPicking vendor |
| --- | --- | --- | --- | --- | --- | --- |
| TOFsulfasMS4GHzDualMode+DADSpectra+UVSignal272-NoProfile.d | G6220A TOF (layout 4), centroids only, DAD spectra + signal | A | A | A | A | A (1) |
| GFb_4Scan_TimeSegs_1530_100ng.d | 6410 QQQ (layout 5), scan + product ion + MRM | A | A | A | A | A (1) |
| MRM Neg C5.d | 6410 QQQ, MRM negative | A | A | A | reads, one value not written (3) | A (1) |
| RS080806_APCI_PIscan_CE35.d | 6410 QQQ, product ion, APCI | A | A | A | A | A (1) |
| RS080806_NL_448.2_001.d | 6410 QQQ, neutral loss | A | A | A | A | A (1) |
| RS080906_MMI_PIscan_CE35_250ms.d | 6410 QQQ, product ion, multimode source | A | A | A | A | A (1) |
| Thyrxox 5 TS Diff Scan B.d | 6410 QQQ, negative, scan + product ion + MRM | A | A | A | A | A (1) |
| 3T3-L1_LD.d (4) | G6549A Q-TOF (layout 6), data-dependent MS/MS, profiles + centroids, LowflowPump signals | A (5) | | | | A (5) |
| reserpine-MS2sim-010.d | 6410 QQQ, SIM | A (2) | | A (2) | | |
| ImsSynth*.d (6) | 6560 IM-QTOF: drift scans, all-ions frames | A (6) | | | | |

The image's msdiff agrees with tier A on all 36 mzML outputs. The tarball's reference mzML files predate
ed8dc8a (no instrument serial number, no TIC `ms level` array, no neutral-loss spectra, different lowest
observed m/z and TOF calibration), so `tests/reference.rs` diffs against the cached ed8dc8a oracle output
instead; the pwiz reference `GFb_4Scan_TimeSegs_1530_100ng-combineIMS-globalChromatogramsAreMs1Only.mzML`
still matches and is tested.

(1) `peakPicking vendor` returns the centroids stored in `MSPeak.bin` for TOF and Q-TOF scans, under
pwiz's name "Agilent/MassHunter peak picking" (`SpectrumListAgilent::stores_centroids`, since 2026-12-21; see
[DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking)). A layout-5 scan with a profile block and a
one-point centroid block (12 bytes, the length of a one-bin quadrupole profile) is a centroid list
(PXD073416 scan 14213). Triple-quadrupole profiles have no stored centroids: the local maximum picker
runs with a warning, as in the oracle, and is recorded as such. The QQQ cells of this column were
measured with an earlier wiring of the same picker. The MRM Neg C5 cell is tier A because the picker
reads no zero-intensity one-point spectra there (MRM scans stay chromatograms without `--srmAsSpectra`).
(2) Compared by `sim_triple_quadrupole` in `crates/rawbridge/tests/agilent_public_data.rs`; see "SIM".
(3) A spectrum of fewer than 10 points without a positive intensity: pwiz's lowest observed m/z loop reads indexes
0 to 9 whatever the array size, so what it writes is undefined (MRM Neg C5.d `--srmAsSpectra`: 0.0 for 2482 spectra,
nothing for 13, 2.2e-308 for 2). We write no lowest observed m/z. The same holds for DAD spectra.
(6) ImsSynthCCS.d, ImsSynthAllIons.d and ImsSynth_Chrom.d against oracle output made for round 2
(`~/Data/public/rawbridge/agilent/oracle/ims/{default,combine}`, default and
`--combineIonMobilitySpectra`), spectra and chromatograms in full: `crates/rawbridge/tests/agilent_ims.rs`.
See "Ion mobility (6560)".
(4) A 904 MB proteomics run (1934 scans: 958 MS1, 976 MS/MS), not a pwiz fixture, kept at
`~/.cache/msconvert-rs/large/inputs/agilent/3T3-L1_LD.d` (`crates/rawbridge/tests/agilent_qtof.rs` skips without it).
(5) Oracle slices only (a whole default conversion is several GB): `--filter "index 0-299"` and
`--filter "index 900-1199"`, each also with `--filter "peakPicking vendor"` first; all four tier A, and
`msc-msdiff` finds no difference beyond the sourceFile location of the compared files. Slices: 171 MS1 +
129 MS/MS and 75 MS1 + 225 MS/MS; with vendor peak picking 84 of the first 300 spectra are empty (no stored
centroids). A two-spectrum slice (`index 1292 1341`) settled precursor grouping across charge states.

## Reconstructed MHDAC behaviour

| What pwiz writes | Source here | Rule (fixtures) |
| --- | --- | --- |
| identify | directory with `AcqData/mspeak.bin` or `msprofile.bin` | names matched case-insensitively (pwiz runs on Windows); a path containing `.d/AcqData/mspeak.bin` is identified too but `read` needs the directory |
| device type, `instrument model` userParam | Devices.xml `<Type>` / `<Name>` of the MS device | 2 = Quadrupole (single quadrupole, GC: MSV000090294, MTBLS12618), 4 = TimeOfFlight "TOF" (TOF fixture), 5 = TandemQuadrupole (the 6410 fixtures), 6 = Q-TOF "QTOF" (3T3-L1_LD.d). Every other code is an LC module, see "Device signals" |
| single quadrupole instrument configuration | device type 2 | quadrupole, electron multiplier (MSV000090294) |
| Q-TOF instrument configuration | device type 6 | quadrupole, quadrupole, time-of-flight, microchannel plate, photomultiplier (orders 2-6); activation beam-type CID (3T3-L1_LD.d) |
| Q-TOF profile spectra | MSProfile.bin block (LZF, i32 counts on a flight-time grid), DefaultMassCal.xml calibration | MHDAC returns every bin of the block calibrated (`mz(first + k * step)`) plus one zero bin at k = n: the scan window is m/z(bin 0) to m/z(bin n) (equal to the block's MaxX) and spectra whose last stored bin is non-zero end with that zero; pwiz's zero-run trimming does the rest. m/z within 2e-11 relative |
| Q-TOF centroids (`peakPicking vendor`) | MSPeak.bin block | as stored; a scan whose centroid block holds 0 points gives an empty centroid spectrum with scan window 0-0 and `centroided min/max` |
| Q-TOF TIC, base peak intensity | MSScan `TIC`, `BasePeakValue` times `ChromScaleFactor` (as f32), 1 where the records have none (PXD031771) | spectra and the TIC chromatogram (factors 1.648, 5.363, 2.687 on 3T3-L1_LD.d); the precursor intensity stays the unscaled TIC. `rawbridge::Run` gives a spectrum's TIC and base peak intensity without the factor, on the scale of its peaks (MSV000090781 scanId=4908: 27186 and 978, msconvert 182395 and 6561.5) |
| Q-TOF precursor | MSScan `DDScanID`, `ChargeState`, `MzOfInterest` | spectrumRef `scanId=<DDScanID>`, charge state when > 0. The selected ion and isolation target m/z: all MS/MS `MzOfInterest` values of the file, sorted ascending, are split wherever a value lies 10 ppm or more above the previous one (`(upper - lower) / lower`), and every scan reports the mean of its run (summed in row order), whatever its time, survey scan or charge. Exact on every MS/MS scan of 3T3-L1_LD.d's oracle slices (354), PXD007772 (578), PXD020215 (699), PXD020434 (1296) and PXD032664 (105): the limit itself with chosen precursors written into PXD007772 (`scripts/agilent_precursor_groups.py`): 280 pairs within three last bits of it; runs chain across more than 14 ppm end to end, and values 0.1 ppm apart in different runs stay apart. (The earlier rule, "every scan within 10 ppm of this one", fails on 55 of these 2678 scans.) |
| Q-TOF centroid-only records | MSScan record with a single centroid block (format 2) and no profile block | MSPeak.bin centroids as stored, `centroid spectrum`, scan window = first/last point with `centroided min/max`; the file content is centroid only. An MSProfile.bin beside them that no record names is ignored (PXD020215, PXD020434, PXD032664 hold one; PXD007772 does not) |
| TOF profile spectra | MSProfile.bin block (device type 4) with MSMassCal.bin | as the Q-TOF profiles, except the extra zero bin past the last stored one: MHDAC appends it (and the scan window reaches m/z(bin n)) only when the last stored bin is non-zero; otherwise the window ends at m/z(bin n-1) (PXD073416, G6230B: 201 and 96 of 297 scans). File content mixed; 57 scans with an empty centroid block |
| sample | sample_info.xml `Sample Name` | `<sample id="<name>" name="">` with `sample name` = the name (3T3-L1_LD.d: "01", blank Sample ID) |
| pump signal chromatograms | `LowflowPump<n>`, `BinPump<n>`, `IsoPump<n>` `.cd`/`.cg` | `A:  Pressure` (pressure chromatogram, bar x 1e5 written as pascal) and `B:  Flow` (flow rate chromatogram, stored value x 1e-6 whether stored in µL/min (LowflowPump) or mL/min (BinPump, IsoPump), labelled µL/min as pwiz does); solvent ratios, piston directions, tuning curves and the HiP-ALS/MicroHiP-ALS temperature are not written (3T3-L1_LD.d, PXD007772, PXD020215, PXD032664, PXD073416) |
| VWD signal chromatograms | `VWD1.cd`/`.cg` | the detector signals (kind 1: `VWD1 A: Wavelength=214 nm`, `B: Wavelength=280 nm`) as absorption chromatograms, values as stored; its reference, lamp and temperature curves (kind 2) are not written (PXD073416) |
| signal chromatogram order | Devices.xml | by device in Devices.xml order (the n-th device of a name owns `<Name><n>.cd`), signals in file order within a device: IsoPump before BinPump (PXD020215), BinPump before LowflowPump (PXD032664), VWD, BinPump 1, BinPump 2 (PXD073416) |
| instrument serial number | Devices.xml `<SerialNumber>` of the MS device | "0" (TOF), "USxxxxxxxx"; written only when non-blank (Thyrxox has none) |
| ionization source | MSScan `IonMode` | 2 -> electron ionization (+ direct inlet, MSV000090294), 64 -> ESI (microelectrospray + electrospray inlet), 512 -> nanoESI (nanoelectrospray + nanospray inlet, PXD032664), 2048 -> Agilent Jet Stream (also nanoelectrospray + nanospray inlet, Panorama 1965), 32 -> APCI (+ direct inlet), 1 -> multimode: no source and so no componentList (RS080906_MMI) |
| scan type | MSScan `ScanType` | 1 scan (MS1 spectrum), 256 MRM (SRM spectrum), 512 product ion (MSn spectrum), 2048 neutral loss (constant neutral loss spectrum), 2 SIM (SIM spectrum) |
| polarity | MSScan `IonPolarity` | 0 positive, 1 negative |
| spectra format (fileContent) | per scan: quadrupole profile = profile; point list / TOF centroids = peak; TOF scans declare both | Mixed (GFb, Thyrxox, TOF), Profile (APCI, NL, MMI) |
| TIC, base peak intensity | MSScan `TIC`, `BasePeakValue` as f32 | pwiz writes floats (5 fractional digits) |
| base peak m/z, scan start time | MSScan `BasePeakMZ`, `ScanTime` | doubles |
| spectrum data | quadrupole profile: MSProfile.bin format 2 block, every bin, m/z = the f32 grid point `first + k * 0.1` written through its 7-significant-digit decimal form (150.1, not 150.10000610351562; all 2.1 million profile points of the fixtures); point lists: MSPeak.bin, see "Point lists"; TOF: MSPeak.bin centroids | when MSScan declares a TOF profile but MSProfile.bin is absent, MHDAC returns the centroids for the profile call (TOF fixture: "NoProfile") |
| scan window (`getMeasuredMassRange`) | first and last x of the returned (untrimmed) spectrum | quadrupole profile 150-1600, 50-1600, 100-800 (equals MSScan MeasuredMassRangeMin/Max where the layout has them; Thyrxox's does not); point lists and TOF centroids: first/last point, with `centroided min/max` |
| collision energy | abs(MSScan `CollisionEnergy`) | negative scans store -20, pwiz writes 20.0 (MRM Neg C5, Thyrxox) |
| collision energy of MRM transitions with `IsCollisionEnergyDynamic` set | the acquisition method, `AcqData/<method>.m/192_1.xml` | that of the `scanElement` with the nearest `ms2LowMz` in the scan's time segment and scan segment (`TimeSegmentID`, `ScanMethodID` = their `index`), the first on ties, Q1 not used; 0 when the method has none for that segment, with a warning here (MTBLS13463, and copies with edited methods). With the flag at 0 the stored energy is used, also when the method says otherwise |
| precursor peak intensity | MSScan `TIC` (double) | product ion and MRM scans: pwiz's precursor intensity equals the scan's TIC (GFb 1.339782e06, Thyrxox 71.0) |
| MRM transitions | MRM rows grouped by time segment, scan method, Q1, collision energy, polarity | every product (point index) of a group gives one transition per distinct stored product m/z; Q3 = stored m/z - 0.004, rounded to 10 decimals (480.25 -> 480.246, 196.0 -> 195.996, 813.150024414 -> 813.146024414); start/end = first/last row time of the group; all transitions of an index share the group's chromatogram (Thyrxox Q3 126.795804687 and 126.796003052 are identical 96-point chromatograms) |
| order of the transitions | the values above | positive before negative (MSV000102622, one change of polarity in 443), then Q1, Q3, start time. The same Q1 and Q3 in several retention time windows are separate transitions (23 of 23 in PXD059148, MTBLS14924 and MSV000102622) |
| transition order | sorted by Q1, then Q3 | MRM Neg C5 (Q1 ascending while start times descend), Thyrxox, GFb |
| SRM chromatogram | as pwiz: CID, collision energy without unit, product target Q3 | |
| DAD signal chromatogram | `DAD1.cd`/`DAD1.cg` signal A | id `DAD1 A: Sig=272,16 Ref=360,100` (file stem, signal name, description), times `t0 + k * dt` in minutes, values as stored (no scale), absorbance unit; the TCC1 readings are not written |
| DAD spectra | `DAD1.sd` index + `DAD1.sp` values | ids `merged=<index> row=<row>` after the MS spectra, wavelength `first + k * step` nm, values as f32 |
| MassHunter software version | constant "8.0" | identical for the 2006 QQQ and 2007 TOF acquisitions: the data-access library's version, not the acquisition software's |
| startTimeStamp | Contents.xml `AcquiredTime` + "Z" | zone-less `YYYY-MM-DDTHH:MM:SS` on the pwiz fixtures; already ending in `Z`, written as is (PXD007772, PXD020215, PXD020434); with a fraction and offset (`2024-06-26T20:31:03.5335585+09:00`) converted to UTC with the fraction dropped (`2024-06-26T11:31:03Z`, 3T3-L1_LD.d) |
| sourceFile list | every file of AcqData except .mzxml/.mzdata/.mgf/.ms2/.txt, NTFS order (upper-cased ordinal); default = last `.bin` | |
| `globalChromatogramsAreMs1Only` | TIC of the rows with MS level 1 | pwiz reference GFb_4Scan_TimeSegs_1530_100ng-combineIMS-globalChromatogramsAreMs1Only.mzML (Reader::Config only; msconvert has no option for it) |

### Point lists

Quadrupole point lists in MSPeak.bin hold n m/z, then n intensities:

| Bytes per point | Stored as | Seen in |
| --- | --- | --- |
| 8 | f32 m/z, i32 or f32 intensity | the 6410 fixtures |
| 12 (format 3) | f64 m/z, f32 intensity | triple quadrupoles, B.07.00 to 10.1: PXD028510, PXD059148, MTBLS13463, MTBLS14924 |
| 16 (format 1, no MSProfile.bin) | f64 m/z, f64 intensity | triple quadrupole 12.3 (MSV000102622); GC single quadrupoles (MSV000090294, MTBLS12618) |

Single quadrupole m/z are single-precision numbers: msconvert writes the shortest decimal of each (74.1, not
74.0999984741211; all 610718 points of MSV000090294). SIM m/z of a triple quadrupole are rounded to 0.01 (609.296875
is 609.3, 500.09375 is 500.09).

### SIM

Each m/z monitored anywhere in the run is one transition, in m/z order. Its Q1 is that m/z less 0.05. Its
intensity in every scan of the run, full scans included, is the sum of the points from 0.05 below to 0.05 above the
m/z, and it starts and ends with the run. Scan methods make no difference. Equal to msconvert on
reserpine-MS2sim-010.d, on MTBLS12618 N3.D (2102 SIM and 2100 full scans) and on four edited copies: ions that
change halfway, with and without a new scan method, ions that alternate, and a run that starts and ends with full
scans.

msconvert fails on N3.D as deposited ("Validation failed for time segment - 2": a time segment without scans); this
reader reads it. The comparison is with a copy without that segment.

## Ion mobility (6560)

pwiz reads 6560 data through MIDAC, not MHDAC. What it reports was reconstructed from the oracle on
ImsSynth*.d (pwiz fixtures) and MTBLS427 `20150813_1_pos_GC.d` (G6560A, 12480 drift scans, 30 frames).

| MIDAC value | Taken from | Rule |
| --- | --- | --- |
| frames | `IMSFrame.bin` (through `IMSFrame.xsd`), `IMSFrameMeth.xml` | every frame in file order, named 1, 2, ... (frames without drift scans included) |
| drift bins per frame | first frame's method `MaxMsPerFrame` | less one (the frame-summed spectrum): 355 gives 354 (ImsSynth*), 417 gives 416 (MTBLS427); `scanId` = frame index * that + drift bin - 1 |
| drift scan | MSScan drift-bin records (`DriftBin` > 0) | listed when stored (non-empty) in drift order; demultiplexed files also store their empty ones, as a 20-byte block and a TIC of 0, and those are not listed (MSV000103159: 145654 of 331155 listed); drift time (bin - 1) * `FrameDtPeriod` |
| drift-scan array | the stored bins of the MSProfile.bin block | bin 0 at zero intensity (not when the first stored bin is 0 or 1; where the grid starts below m/z 5, the bin nearest to m/z 5 takes the place of bin 0: MSV000099489 and copies with other calibrations; msconvert fails on points stored below it, which are kept here), every stored bin (stored zeros included), a zero before and after each run of non-zero bins where at least two bins are missing, nothing after the last stored bin; then pwiz's zero-run filter. A one-bin gap between non-zero bins gets no zero (MTBLS427) |
| scan window | that array | its first and last m/z |
| combined frame (`--combineIonMobilitySpectra`) | the drift-scan arrays | each drift scan's array unfiltered, closed by a zero as far after its last point as that is from the one before it; `raw ion mobility array` = its drift time; spectrum id `merged=N frame=N`; drift time (`MaxMsPerFrame` - 2) * `FrameDtPeriod` / 2 of the frame's own method; scan window the m/z of the method's `MinMsBin` and `MaxMsBin`. All m/z are equal on every ion mobility run compared (2e-16 relative at most) |
| TIC, base peak, lowest and highest m/z | the written arrays | pwiz's `calculatePeakMetadata` (points of non-zero intensity) |
| spectra format (fileContent) | method `TfsStorageMode` | 1: centroid and profile (MTBLS427, MSV000090864, MSV000103159); 2: profile (ImsSynth*) |
| MS level, collision energy | frame `FragClass`, method `FragEnergySegments` | `FragClass` 2: MS2 all-ions, collision energy = the ramp's last (and largest) energy (ImsSynthAllIons: 20, 20, 30 eV gives 30), or without a ramp the frame record's `FragEnergy`, not the method's (MSV000099489, 21 eV; a copy of ImsSynthAllIons with 30 in the method and 25 in the frames gives 25), precursor CID with a window over the scan window; 0 or 1: MS1, no energy allowed |
| TIC chromatogram | frame `FrameScanTime`, `FrameTic` | one point per frame; `FrameTic` as stored (NaN when unset, as pwiz writes it); ms level 1 for every frame; MS1-only keeps the low-energy frames (pwiz reference ImsSynthAllIons-combineIMS-globalChromatogramsAreMs1Only.mzML) |
| metadata | Contents.xml | instrument model `InstrumentName`, MassHunter version `AcqSoftwareVersion`, no serial number, no ionization mode (no componentList) |

Refused, because the drift time, m/z, intensities or MS level are not known: frame methods other than sample frames
with a single trap (`FrameType`, `ImsTrapMode` 1; `ImsGateMode` 1 or 2; `ImsMuxProcessing` 1 none or 3 after the
run, not 2 in real time);
compressed drift-bin blocks; a drift scan whose first stored bin is a zero; frames out of order; drift-bin widths that
change between methods; high-energy frames without a ramp or an energy of their own (msconvert writes them as MS1) or
whose ramp does not end at its largest energy; low-energy frames with a collision energy; drift records with an m/z of interest;
`--acceptZeroLengthSpectra` and `ignoreZeroIntensityPoints` (MIDAC's empty bins and zero-free frames).
Device signals and DAD spectra are not written next to ion-mobility data, as in msconvert (MSV000090864; MTBLS427 with
the DAD files of MTBLS8088).

- **Drift time to CCS** (`SpectrumListIonMobility`; no conversion path uses it, pwiz has it for Skyline). From
  the single-field calibration in `AcqData/OverrideImsCal.xml`: t = TFix + Beta * CCS * sqrt(m / (m + drift gas
  mass)). Gives the six values of pwiz's SpectrumList_IonMobility_Test on ImsSynth_Chrom.d both ways.
  Only that instrument and writer (G6560sim, B.06.00 (B6000)) in N2 can convert; charges other than 1 give NaN.

## Device signals

Which signals of an LC module's `.cd`/`.cg` files pwiz writes follows from the type code of the device in
Devices.xml. Found by giving every code from 0 and 7 to 60, and 64, 99 and 100, to the capillary pump of
PXD001507 and to a DAD signal copied into that run (`scripts/agilent_lc_modules.py`):

| Type code | Written |
|---|---|
| 10-19 (14 DAD, 15 VWD), 43, 50-52, 99 | detector signals (kind 1) |
| 20-23 (samplers), 30-35 (pumps: isocratic, binary, 33 capillary, 34 nano, 35 low flow), 42 | the curves (kind 2) named Pressure and Flow, whatever the case and surrounding blanks |
| 0, 7-9, 24-29, 36-41 (40 column compartment, 41 chip cube), 44-49, 53-60, 64, 100 | nothing |

The chromatograms are in Devices.xml order, detectors and pumps alike. Signal files that no device names are
ignored. pwiz takes Pressure as bar and Flow as it stands, without reading the unit.

## Modes that fail closed

A run is refused only where its m/z, intensities, precursors, retention or drift times, or MS levels would have to
be guessed.

**Read with a warning** ("not compared with msconvert's output") when no run of that model, writer and polarity was
compared: All Ions, Targeted MS/MS, profile-only Q-TOF data and 6560 ion mobility. Compared:

| Mode | Model | Writer | Polarity | Run |
|---|---|---|---|---|
| 6560 ion mobility | G6560A, G6560sim | `6560 IM-QTOF B.06.00 (B6032)`, `6200 series TOF/6500 series Q-TOF B.06.00 (B6000)` | positive | MTBLS427, ImsSynth*.d |
| 6560 multiplexed, not demultiplexed; recalibrated by IM-MS Reprocessor | G6560A | `6200 series TOF/6500 series Q-TOF B.09.00 (B9044.1 SP1)` | positive | MSV000090864 |
| 6560 demultiplexed after the run (PNNL PreProcessor) | G6560C | `6200 series TOF/6500 series Q-TOF (11.0.203.0)` | negative | MSV000103159 |
| Q-TOF All Ions | G6546A | `6200 series TOF/6500 series Q-TOF (11.0.221.1)` | positive | MTBLS8088 |
| Targeted MS/MS (self-referencing product-ion scans) | G6545B | `6200 series TOF/6500 series Q-TOF B.08.00 (B8058.0)` | negative | MTBLS1334 |
| Profiles only (no centroid block, no MSPeak.bin) | G6520B, G6538A | none named | positive | MSV000090781, PXD000479 |

msconvert's output does not depend on these names: copies of MTBLS8088, MTBLS1334 and MTBLS427 with another model and
writer give the same spectra, and copies of these and PXD000479 with the other polarity differ in the polarity term
only. Ours equals msconvert's on all of them.

**Left out with a warning, spectra read:** an LC module's signals (missing or cut-off `.cg`, type code, signal kind, unit
or scale not known: see "Device signals"); DAD spectra (more than one `.sd` file, a file of another detector, a missing or
cut-off `.sp`); a start time in a form other than the three above; an ion source of unknown `IonMode`. The
"Sample ID" of sample_info.xml is not written, as in pwiz.

**Empty without a warning:** scans that store no points and no total ion current. A Q-TOF scan whose profile and centroid
blocks are both empty is a centroid spectrum where the profile block's offset is -1 (PXD001157), else a profile
spectrum (edited copies of MTBLS1334), as in msconvert.

**Empty with a warning:** Q-TOF scans with a total ion current but no stored points (17 of 9731 in MTBLS6933, 503 of 17168 in PXD041903). msconvert
writes them as empty spectra too, without a warning.

**Refused:**

- SIM scans of both polarities, or together with MRM scans (no public file found; the order of the transitions is unknown).
- Ion-mobility data outside the verified frame modes (see "Ion mobility (6560)").
- Values the reader would have to guess: a scan whose `MassCalOffset` is not 0 but names no readable
  MSMassCal.bin record (0 means the default calibration); a calibration with other steps than Traditional and
  Polynomial, an unreadable number, or use flags that do not fit its coefficients; time-of-flight centroids
  without a calibration; 8-byte point lists that match MaxY neither as i32 nor as f32; no MSScan.xsd, or one
  without a field the scans are written from; an MSScan.bin that ends inside a record; targeted IM-MS/MS
  (IMSFrame `IsolationMz` set).
- A user calibration (see "User calibrations") in ion-mobility data, or whose index leaves out a scan, lists
  one twice, or points outside MSUserCal.bin.
- Devices.xml type codes 1 and 3 (ion trap); several MS devices; MSScan layouts other than 2 (single quadrupole),
  4 (TOF), 5 (QQQ) and 6 (Q-TOF).
- TOF (device type 4): scan types other than 1; profile records whose centroid block is empty without an
  MSProfile.bin. TOF profiles are verified on one G6230B acquisition (PXD073416) only.
- Q-TOF (device type 6): records with a profile block but no MSProfile.bin; centroid-only records with more
  than one block; scan types other than 1 and 512;
  `ChromScaleFactor` not positive. Q-TOF All Ions (MS1 scans at a positive collision energy, reported as MS2
  with a window over the scan window; MTBLS8088) and Targeted MS/MS (product-ion scans naming themselves as
  survey scan: no precursor spectrumRef; MTBLS1334) are read. Profiles, TOF and Q-TOF alike, end with one zero
  bin past the last stored one only when that bin is non-zero (PXD073416, 3T3-L1_LD.d, MTBLS1334, MTBLS8088;
  the earlier "always" rule for Q-TOF came from 3T3-L1_LD.d alone and fails on 6545/6546 data).
- `ScanType` codes other than 1, 256, 512, 2048 (precursor ion, neutral gain, total ion, ...); MS levels that
  do not match the scan type; polarity codes other than 0 and 1.
- MS1 scans with a non-zero collision energy outside Q-TOF All Ions, negative collision energies in
  positive scans, MS/MS scans without an m/z of interest, records with parent scan or precursor charge fields
  (except Q-TOF product-ion scans).
- Quadrupole profiles sampled at a step other than 0.1 m/z (the m/z grid and its decimal conversion are
  verified at 0.1 only).
- Triple-quadrupole records with other than one spectrum block, blocks other than the quadrupole profile
  (format 2, 8 + 4n bytes) and point lists (see "Point lists"), empty spectra. Single-quadrupole records other than
  point lists of 16 bytes per point.
- MRM: two transitions of the same polarity, Q1, Q3 and start time; a group whose rows hold different product
  counts (order and merging unverified).
- Directories without spectra: no MSPeak.bin, and MSProfile.bin missing or empty (PXD031927 SNT_Rat_1_2.d was
  deposited so: 0 bytes). pwiz fails on it too ("Could not find file ...MSPeak.bin").
- A file path (`.d/AcqData/MSPeak.bin`) instead of the `.d` directory (pwiz's `fillInMetadata` fails on it too).

## Public data

Six public PRIDE acquisitions (downloaded 2026-12-19, all CC0 except PXD007772, "EBI terms of use") and
four MetaboLights acquisitions (downloaded 2026-12-20, "EMBL-EBI Terms of Use"; the MetaboLights oracle
output of MTBLS427 with `--combineIonMobilitySpectra` is under `oracle/MTBLS427/combine/`),
unzipped under `~/Data/public/rawbridge/agilent/<accession>/` with their oracle default output under
`oracle/<accession>/`; `crates/rawbridge/tests/agilent_public_data.rs` diffs spectra and chromatograms in full and
skips a case whose files are missing (`RAWBRIDGE_PUBLIC_DATA` overrides the root). None is committed: the
smallest `.d` is 7 MB unzipped.

| Accession | File (SHA-256 of the zip) | Instrument, mode | Result |
| --- | --- | --- | --- |
| PXD007772 | 160915KatESPsample11.d.zip (f0e6ce68...6e366d) | G6550A Q-TOF, peptide DDA, centroids only, no MSProfile.bin, MSMassCal.bin, BinPump | matches the oracle (866 spectra, 578 MS/MS) |
| PXD020215 | MC2.d.zip (1015274d...130c98) | 6550 Q-TOF, peptide DDA, centroids only, unreferenced MSProfile.bin, IsoPump + BinPump | matches (4150 spectra, 699 MS/MS) |
| PXD020434 | FliMn-100-MS2.d.zip (9ec0be7e...049455) | 6550 Q-TOF, peptide DDA, as PXD020215 | matches (4595 spectra, 1296 MS/MS) |
| PXD032664 | 210217_SEC4_AspN.zip (b0f90ffd...762cc3) | 6550 Q-TOF, peptide DDA (AspN), nanoESI, BinPump + LowflowPump | matches (16200 spectra, 105 MS/MS) |
| PXD073416 | 240725BP42568-1.zip (a985d729...bb1051) | G6230B TOF, profile + centroids, MSMassCal.bin, VWD + 2 BinPumps (intact protein) | matches (297 profile spectra) |
| PXD001507 | NaiveSFUnselB02.zip, HemocyteCellIngelS4_6.d (a7fa6e39...74ce2dbd) | G6520A Q-TOF chip DDA, centroids only, CapPump + NanoPump | matches (9287 spectra, 3929 MS/MS; 1531 MS1 scans without points) |
| PXD031402 | ecoli_4.zip (65589500...bb7db474) | 6550 Q-TOF, lysate DDA, IsoPump + BinPump | matches (11951 spectra, 7165 MS/MS), also with vendor peak picking; not kept as a test |
| PXD028577 | 2HepRG_1KO_02.zip (99bb8a52...168ea7) | 6550 Q-TOF, lysate DDA | matches (63077 spectra, 56756 MS/MS), also with vendor peak picking; not kept as a test |
| PXD000813 | GiRBC_GlcNAc_ingel_soluble_Br02.zip (77e83686...59a4c4f7) | G6520A Q-TOF chip DDA, centroids only | matches (9250 spectra, 3678 MS/MS), both modes; not kept |
| PXD000479 | ZF48hrEmb_MSMS3_r1.d.zip (646af086...945a3abd) | G6538A Q-TOF DDA, profiles only | matches (2510 spectra, 1846 MS/MS); with `peakPicking vendor` the open picker, as no centroids are stored; not kept |
| PXD051519 | 2-1_001.d.zip (2c8239b8...28a151d1) | G6530A Q-TOF DDA | matches (3852 spectra, 1419 MS/MS), both modes; not kept |
| PXD031771 | Parental_2.d.zip (fa16efb4...1940f309) | G6530B Q-TOF DDA, centroids only, no `ChromScaleFactor` in the records | matches (25435 spectra, 18042 MS/MS), both modes |
| PXD057471 | Band7.d.zip (9640947b...3ba3a190) | G6540A Q-TOF DDA | matches (9211 spectra, 4169 MS/MS), both modes; not kept |
| PXD024744 | UW_24_h.zip, MP11B.d (6b06a383...fbc419b3) | G6545B Q-TOF DDA, DAD spectra | matches (20823 spectra, 9685 MS/MS), both modes; not kept |
| PXD014285 | wt_Glc_10hr_R3 (fd7ecd2f...b1425cae) | G6550A Q-TOF DDA | matches (34006 spectra, 22460 MS/MS), both modes; not kept |
| PXD029605 | R__48h_3.d.zip (bef91703...9e80727b) | G6550A Q-TOF DDA | matches (36463 spectra, 22951 MS/MS), both modes; not kept |
| PXD041903 | 20190423_Alex11.d.zip (0e4cb43b...133f2850) | G6550A Q-TOF DDA | matches (17152 spectra, 1633 MS/MS), both modes; not kept |
| PXD059765 | SALT2_3.d.zip (a1665c8c...378b88a3) | G6550A Q-TOF DDA | matches (38395 spectra, 26302 MS/MS), both modes; not kept |
| PXD031927 | SNT_Rat_1_2.d.zip (9b4d6f94...6a0661) | 6550A Q-TOF Chip-cube, deposited without spectra (MSProfile.bin of 0 bytes, no MSPeak.bin) | fails closed; pwiz fails too |
| MTBLS1334 | STD_neg_MSMS_1min0069.d.zip (3b654ca1...522348) | G6545B Q-TOF, Targeted MS/MS by infusion, profiles + centroids, negative | matches (575 spectra) |
| MTBLS8088 | Me_27_UV_auto_POs_2.d.zip (1d33bef7...e1f63bf09) | G6546A Q-TOF, Auto MS/MS (DDA), DAD, HiP-ALS, IsoPump, BinPump, TCC | matches (4030 spectra incl. DAD, 6 chromatograms) |
| MTBLS8088 | P_UV2_2_allions.d.zip (4763ea4f...38a333) | G6546A Q-TOF, All Ions (0, 10, 20, 40 eV), LC modules as above | matches (3510 spectra incl. DAD) |
| MTBLS427 | 20150813_1_pos_GC.d.zip (23b0ac17...1ce52) | G6560A IM-QTOF, MS1 frames, single gate, MSMassCal-free two-step calibration | matches, drift scans (12480) and combined (30 frames) |

Runs drawn at random from the public repositories (2026-12-26), each compared in full with msconvert, metadata
included; the numbers are the first digits of the SHA-256 of `AcqData/MSScan.bin`:

| Accession | Run | Instrument, mode | Result |
| --- | --- | --- | --- |
| PXD028510 | 24.d (57577f78) | triple quadrupole, B.07.00, MRM | matches (68 transitions; 19610 scans with `--srmAsSpectra`) |
| PXD059148 | 6383DG_0717_019_F1.d (fbb5f428) | triple quadrupole, B.08.02, MRM in retention time windows | matches (15456 scans) |
| MTBLS14924 | IM-CDENs5.d (eabdab73) | triple quadrupole, 10.1, dynamic MRM | matches (65674 scans) |
| MTBLS13463 | 20240205_AV005-AV148 NUCS_176.d (20684c02) | 6495C, 10.1, MRM with the collision energies in the method | matches (11123 scans) |
| MSV000102622 | MP0015_20260616_Sample3_6.d (0c8db7f8) | 6495D, 12.3, dynamic MRM, 437 positive and 6 negative transitions | matches (73066 scans, 11 of zero intensity as in (3)) |
| MSV000090294 | ABF_Pp_KM436_FAMEs_r3_12.D (3c0f5391) | GC single quadrupole, electron ionization, full scans | matches (5017 spectra) |
| Panorama 1965 | plate3-a3.d (5ac5b9b1; not random, chosen for its source) | 6495C, Agilent Jet Stream source (`IonMode` 2048), MRM | matches, ion source included |
| MTBLS12618 | N3.D | GC single quadrupole, SIM and full scans | msconvert fails; matches without the empty time segment (4202 scans) |
| MSV000103159 | S815172745.d.DeMP.d (d5455df6) | 6560C, demultiplexed, negative | matches, drift scans (145654) and combined (669 frames) |
| MTBLS6933 | 20220221-TS22C004-TPSHH-W-neg.d | Q-TOF DDA, centroids only, DAD; 17 MS/MS scans without their points | matches, both modes |
| PXD041903 | 20190423_Alex7.d | 6550 Q-TOF DDA, centroids only; 503 scans without their points | matches (17168 spectra), both modes |
| PXD001157 | 20110907_06.d | Q-TOF MS1, profiles and centroids; 1807 of 3617 scans empty | matches (3617 spectra), both modes |
| MSV000099489 | 2025-03-26 22.59.58-C250-0004-updated.d | 6560, all-ions frames at a fixed energy | matches, combined (830 frames) and the first 20001 drift scans |

The tests use small edited copies for the last four (and for SIM), made by `scripts/agilent_edited_copies.py`.

No public file shows, and so no comparison covers: chemical ionization, SIM of both polarities or next to MRM, MRM
transitions with the same start time, demultiplexing in real time, ion traps.

Download URLs: `https://ftp.pride.ebi.ac.uk/pride/data/archive/` + `2019/11/PXD007772/`, `2021/09/PXD020215/`,
`2020/09/PXD020434/`, `2023/01/PXD031927/`, `2023/11/PXD032664/`, `2026/09/PXD073416/` + the file name; MetaboLights:
`https://ftp.ebi.ac.uk/pub/databases/metabolights/studies/public/` + `MTBLS1334/FILES/`,
`MTBLS8088/FILES/RAW_FILES/MSMS/POS/`, `MTBLS427/FILES/` + the file name.
m/z of profiles (and of ion-mobility scans) are evaluated as MHDAC and MIDAC do it: the calibration's polynomial at
whole nanoseconds, at the exact end of its range from the whole nanosecond next to that end on. They equal pwiz's
float64 values except for the last bit of about 1 in 10,000, where the C library's power function differs, and, in
combined ion-mobility frames, the zero-intensity point closing each drift scan (up to 2e-10 relative). Stored
centroids are evaluated at their own flight time; pwiz rounds that of some (up to 1e-10 relative).

From MassIVE (downloaded 2026-12-22): MSV000090781 `210923_BlankMeOH_1_10uL_75-100.d`
(`updates/2022-11-24_YHI_I_bfaba124/raw/`, MSProfile.bin 589 MB), G6520B Q-TOF DDA, positive, profiles only
(no centroid block, no MSPeak.bin, no writer in Contents.xml), recalibrated in MassHunter, profiles deflate-compressed
(MSScan.bin header word at byte 100 = 128; LZF files have 512): matches (2714 spectra).
Profile-only records of any other model, writer or polarity are read with a warning.
Not found as small public files: 6545 peptide DDA with a complete `.d` (PXD066660 ships the AcqData files
flattened, without Devices.xml or Contents.xml), and a Q-TOF peptide DDA profile acquisition other than
3T3-L1_LD.d (every small 6550 file found stores centroids only).

## User calibrations

MassHunter Qualitative Analysis can recalibrate a run after the acquisition and save the result in the `.d`
("save new calibration to whole datafile"). It goes to two files next to the acquired calibration, which stays:
`MSUserCalIndex.bin` (per scan: scan id, time, record offset) and `MSUserCal.bin` (records laid out as those of
`MSMassCal.bin`). MHDAC applies it without a message, and so does this reader:

- a scan's record replaces its `MSMassCal.bin` or default calibration; offset 0 means the default calibration,
  also when `MSMassCal.bin` holds a record for the scan;
- either file without the other is ignored, as in pwiz;
- a scan missing from the index, or an offset outside the file, fails (pwiz fails too).

`crates/rawbridge/tests/agilent_public_data.rs` checks this against pwiz output of two public runs with
calibrations written by `scripts/agilent_user_calibration.py`. On a public recalibrated run (MSV000090781
210923_BlankMeOH_1_10uL_75-100.d, G6520B) the same rule gives pwiz's m/z on 61 spectra (12,263 points compared,
within 2e-8 ppm); the correction is 30 ppm, and the whole run is a test case. pwiz needs write access to such a folder: on a read-only mount it fails.

IM-MS Reprocessor (6560) gives every frame a record of its own in a new `MSMassCal.bin`; the original index files are
kept as `IMSFrame[1].bin` and `MSScan[1].bin`, which are not read. MIDAC then uses one calibration for the whole run: the
mean of the frames' scale and time offset. The reader does the same where every frame has a record, all use one frame
method and their polynomials are equal; other recalibrated runs are refused. The rule rests on one run, MSV000090864
`60- Compound 14_1.d` (29 frames; the frames' own records would be up to 11 ppm away from pwiz).
`OverrideImsCal.xml` holds a collision cross section calibration; it changes neither m/z nor drift times
(ImsSynth_Chrom.d has one and matches pwiz).

## Upstream notes

- OpenARaw 2.0.0 cannot open MSScan layouts 4 and 5 (record stride detection; see the decoder table).
- openreadout-agilent-ms 0.4.0: no value defects found on these fixtures. Its `info()` transition summary
  counts 2 MRM transitions for GFb and 8 for Thyrxox where MHDAC reports 3 and 16 (it merges product m/z
  variants); not used here. The DAD signal's `.cd` device id (4) does not match Devices.xml (DAD is
  DeviceID 3), so its trace has no device name; not used here.
