# reader-agilent

Agilent MassHunter `.d` input (`crates/reader-agilent`, package `msc-reader-agilent`).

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
| MRM Neg C5.d | 6410 QQQ, MRM negative | A | A | A | fails closed (3) | A (1) |
| RS080806_APCI_PIscan_CE35.d | 6410 QQQ, product ion, APCI | A | A | A | A | A (1) |
| RS080806_NL_448.2_001.d | 6410 QQQ, neutral loss | A | A | A | A | A (1) |
| RS080906_MMI_PIscan_CE35_250ms.d | 6410 QQQ, product ion, multimode source | A | A | A | A | A (1) |
| Thyrxox 5 TS Diff Scan B.d | 6410 QQQ, negative, scan + product ion + MRM | A | A | A | A | A (1) |
| 3T3-L1_LD.d (4) | G6549A Q-TOF (layout 6), data-dependent MS/MS, profiles + centroids, LowflowPump signals | A (5) | | | | A (5) |
| reserpine-MS2sim-010.d | 6410 QQQ, SIM | fails closed (2) | (2) | (2) | (2) | (2) |
| ImsSynth*.d (3) | 6560 IM-QTOF | fails closed (out of scope) | | | | |

The image's msdiff agrees with tier A on all 36 mzML outputs. The tarball's reference mzML files predate
ed8dc8a (no instrument serial number, no TIC `ms level` array, no neutral-loss spectra, different lowest
observed m/z and TOF calibration), so `tests/reference.rs` diffs against the cached ed8dc8a oracle output
instead; the pwiz reference `GFb_4Scan_TimeSegs_1530_100ng-combineIMS-globalChromatogramsAreMs1Only.mzML`
still matches and is tested.

(1) Measured with the vendor centroiding wiring since removed. **Vendor peak picking is not supported (2026-12-19).** `peakPicking vendor` runs the local maximum picker for every format and warns once; the `register_vendor_centroiding` wiring is removed. See [DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking). At measurement time: `msc_reader_agilent::register_vendor_centroiding()` (src/vendor_centroiding.rs, mode 4,
"Agilent/MassHunter peak picking"). Centroid-only TOF data returns the stored MSPeak.bin centroids;
triple-quadrupole data comes back profile (MHDAC cannot centroid it), so the peak picker falls back to the
local maximum picker with pwiz's warning, as the oracle does. The MRM Neg C5 cell is tier A because the
picker reads no zero-intensity one-point spectra there (MRM scans stay chromatograms without
`--srmAsSpectra`).
(2) and (3): see "Modes that fail closed".
(4) A 904 MB proteomics run (1934 scans: 958 MS1, 976 MS/MS), not a pwiz fixture, kept at
`~/.cache/msconvert-rs/large/inputs/agilent/3T3-L1_LD.d` (`crates/reader-agilent/tests/qtof.rs` skips without it).
(5) Oracle slices only (a whole default conversion is several GB): `--filter "index 0-299"` and
`--filter "index 900-1199"`, each also with `--filter "peakPicking vendor"` first; all four tier A, and
`msc-msdiff` finds no difference beyond the sourceFile location of the compared files. Slices: 171 MS1 +
129 MS/MS and 75 MS1 + 225 MS/MS; with vendor peak picking 84 of the first 300 spectra are empty (no stored
centroids). A two-spectrum slice (`index 1292 1341`) settled precursor grouping across charge states.

## Reconstructed MHDAC behaviour

| What pwiz writes | Source here | Rule (fixtures) |
| --- | --- | --- |
| identify | directory with `AcqData/mspeak.bin` or `msprofile.bin` | names matched case-insensitively (pwiz runs on Windows); a path containing `.d/AcqData/mspeak.bin` is identified too but `read` needs the directory |
| device type, `instrument model` userParam | Devices.xml `<Type>` / `<Name>` of the MS device | 4 = TimeOfFlight "TOF" (TOF fixture), 5 = TandemQuadrupole (the 6410 fixtures), 6 = Q-TOF "QTOF" (3T3-L1_LD.d). 14 (DAD), 22 (MicroHiP-ALS), 35 (LowflowPump) and 40 (TCC) are the verified non-MS modules |
| Q-TOF instrument configuration | device type 6 | quadrupole, quadrupole, time-of-flight, microchannel plate, photomultiplier (orders 2-6); activation beam-type CID (3T3-L1_LD.d) |
| Q-TOF profile spectra | MSProfile.bin block (LZF, i32 counts on a flight-time grid), DefaultMassCal.xml calibration | MHDAC returns every bin of the block calibrated (`mz(first + k * step)`) plus one zero bin at k = n: the scan window is m/z(bin 0) to m/z(bin n) (equal to the block's MaxX) and spectra whose last stored bin is non-zero end with that zero; pwiz's zero-run trimming does the rest. m/z within 2e-11 relative |
| Q-TOF centroids (`peakPicking vendor`) | MSPeak.bin block | as stored; a scan whose centroid block holds 0 points gives an empty centroid spectrum with scan window 0-0 and `centroided min/max` |
| Q-TOF TIC, base peak intensity | MSScan `TIC`, `BasePeakValue` times `ChromScaleFactor` (as f32) | spectra and the TIC chromatogram (factors 1.648, 5.363, 2.687 on 3T3-L1_LD.d); the precursor intensity stays the unscaled TIC |
| Q-TOF precursor | MSScan `DDScanID`, `ChargeState`, `MzOfInterest` | spectrumRef `scanId=<DDScanID>`, charge state when > 0. The selected ion and isolation target m/z is the mean `MzOfInterest` of every MS/MS scan of the file within 10 ppm of the scan's, whatever its time, survey scan or charge (354 precursors of the oracle slices: groups of up to 3 scans, grouped up to 9.787 ppm, separate from 11.215 ppm; a charge 3 and a charge 2 precursor 7 ppm apart share one mean) |
| sample | sample_info.xml `Sample Name` | `<sample id="<name>" name="">` with `sample name` = the name (3T3-L1_LD.d: "01", blank Sample ID) |
| LowflowPump signal chromatograms | `LowflowPump1.cd`/`.cg` | `A:  Pressure` (pressure chromatogram, bar x 1e5 written as pascal) and `B:  Flow` (flow rate chromatogram, stored value x 1e-6, labelled µL/min as pwiz does); solvent ratios, piston directions and the MicroHiP-ALS temperature are not written |
| instrument serial number | Devices.xml `<SerialNumber>` of the MS device | "0" (TOF), "USxxxxxxxx"; written only when non-blank (Thyrxox has none) |
| ionization source | MSScan `IonMode` | 64 -> ESI (microelectrospray + electrospray inlet), 32 -> APCI (+ direct inlet), 1 -> multimode: no source and so no componentList (RS080906_MMI) |
| scan type | MSScan `ScanType` | 1 scan (MS1 spectrum), 256 MRM (SRM spectrum), 512 product ion (MSn spectrum), 2048 neutral loss (constant neutral loss spectrum), 2 SIM (fails closed) |
| polarity | MSScan `IonPolarity` | 0 positive, 1 negative |
| spectra format (fileContent) | per scan: quadrupole profile = profile; point list / TOF centroids = peak; TOF scans declare both | Mixed (GFb, Thyrxox, TOF), Profile (APCI, NL, MMI) |
| TIC, base peak intensity | MSScan `TIC`, `BasePeakValue` as f32 | pwiz writes floats (5 fractional digits) |
| base peak m/z, scan start time | MSScan `BasePeakMZ`, `ScanTime` | doubles |
| spectrum data | quadrupole profile: MSProfile.bin format 2 block, every bin, m/z = the f32 grid point `first + k * 0.1` written through its 7-significant-digit decimal form (150.1, not 150.10000610351562; all 2.1 million profile points of the fixtures); point lists: MSPeak.bin; TOF: MSPeak.bin centroids | when MSScan declares a TOF profile but MSProfile.bin is absent, MHDAC returns the centroids for the profile call (TOF fixture: "NoProfile") |
| scan window (`getMeasuredMassRange`) | first and last x of the returned (untrimmed) spectrum | quadrupole profile 150-1600, 50-1600, 100-800 (equals MSScan MeasuredMassRangeMin/Max where the layout has them; Thyrxox's does not); point lists and TOF centroids: first/last point, with `centroided min/max` |
| collision energy | abs(MSScan `CollisionEnergy`) | negative scans store -20, pwiz writes 20.0 (MRM Neg C5, Thyrxox) |
| precursor peak intensity | MSScan `TIC` (double) | product ion and MRM scans: pwiz's precursor intensity equals the scan's TIC (GFb 1.339782e06, Thyrxox 71.0) |
| MRM transitions | MRM rows grouped by time segment, scan method, Q1, collision energy, polarity | every product (point index) of a group gives one transition per distinct stored product m/z; Q3 = stored m/z - 0.004 (480.25 -> 480.246, 196.0 -> 195.996, 813.150024414 -> 813.146024414); start/end = first/last row time of the group; all transitions of an index share the group's chromatogram (Thyrxox Q3 126.795804687 and 126.796003052 are identical 96-point chromatograms) |
| transition order | sorted by Q1, then Q3 | MRM Neg C5 (Q1 ascending while start times descend), Thyrxox, GFb |
| SRM chromatogram | as pwiz: CID, collision energy without unit, product target Q3 | |
| DAD signal chromatogram | `DAD1.cd`/`DAD1.cg` signal A | id `DAD1 A: Sig=272,16 Ref=360,100` (file stem, signal name, description), times `t0 + k * dt` in minutes, values as stored (no scale), absorbance unit; the TCC1 readings are not written |
| DAD spectra | `DAD1.sd` index + `DAD1.sp` values | ids `merged=<index> row=<row>` after the MS spectra, wavelength `first + k * step` nm, values as f32 |
| MassHunter software version | constant "8.0" | identical for the 2006 QQQ and 2007 TOF acquisitions: the data-access library's version, not the acquisition software's |
| startTimeStamp | Contents.xml `AcquiredTime` + "Z" | zone-less `YYYY-MM-DDTHH:MM:SS` on the pwiz fixtures; with a fraction and offset (`2024-06-26T20:31:03.5335585+09:00`) converted to UTC with the fraction dropped (`2024-06-26T11:31:03Z`, 3T3-L1_LD.d) |
| sourceFile list | every file of AcqData except .mzxml/.mzdata/.mgf/.ms2/.txt, NTFS order (upper-cased ordinal); default = last `.bin` | |
| `globalChromatogramsAreMs1Only` | TIC of the rows with MS level 1 | pwiz reference GFb_4Scan_TimeSegs_1530_100ng-combineIMS-globalChromatogramsAreMs1Only.mzML (Reader::Config only; msconvert has no option for it) |

## Modes that fail closed

- (2) SIM scans (`ScanType` 2): MHDAC's SIM transition Q1 is 609.25 where the record stores 609.3 and the
  point 609.296875 (reserpine-MS2sim-010.d); the rule is not reproducible from one example. The whole file
  fails because the chromatogram list always holds the SIM transitions.
- (3) Spectra of fewer than 10 points without a positive intensity, written with binary data: pwiz's lowest
  observed m/z loop reads indexes 0..9 regardless of the array size, so the value it writes is undefined (MRM
  Neg C5.d `--srmAsSpectra`: 0.0 for 2482 spectra, nothing for 13, 2.2e-308 for 2). Same for DAD spectra.
- Ion-mobility data (`IMSFrame.bin`, Agilent 6560): out of scope.
- Devices.xml type codes other than 4, 5, 6, 14, 22, 35, 40 (single quadrupole, ion trap, other pumps and
  detectors); several MS devices; MSScan layouts other than 4 (TOF), 5 (QQQ) and 6 (Q-TOF).
- TOF (device type 4) acquisitions with an MSProfile.bin: TOF profiles (and MHDAC's centroid and mass-range
  answers next to them) have no oracle fixture. Only centroid-only TOF data is verified; TOF scan types other
  than 1.
- Q-TOF (device type 6): data without MSProfile.bin; scan types other than 1 and 512 (all-ions, targeted
  MS/MS); MS/MS precursors 9.79-11.21 ppm apart (between the grouped and separate distances observed), or
  chains of precursors each within 10 ppm of the next but not of each other; `ChromScaleFactor` not positive.
  Only DefaultMassCal.xml calibration was exercised by the Q-TOF profiles (MSMassCal.bin per-scan calibration
  is verified on TOF centroids only).
- `ScanType` codes other than 1, 256, 512, 2048 (precursor ion, neutral gain, total ion, ...); MS levels that
  do not match the scan type; `IonMode` codes other than 1, 32, 64, or more than one per file; polarity codes
  other than 0 and 1.
- MS1 scans with a non-zero collision energy (pwiz's all-ions MS2 path), negative collision energies in
  positive scans, MS/MS scans without an m/z of interest, records with parent scan or precursor charge fields
  (except Q-TOF product-ion scans).
- Quadrupole profiles sampled at a step other than 0.1 m/z (the m/z grid and its decimal conversion are
  verified at 0.1 only).
- Triple-quadrupole records with other than one spectrum block, blocks other than the quadrupole profile
  (format 2, 8 + 4n bytes) and point lists (format 3, or format 1 of 8n bytes), empty spectra.
- MRM: two groups giving the same (Q1, Q3); transitions of both polarities; a group whose rows hold
  different product counts (order and merging unverified).
- Device signals other than DAD detector signals and LowflowPump pressure (bar) and flow (µL/min), DAD
  instrument curves (signal kind other than 1), unnamed signals, more than one DAD signal or `.sd` file, DAD
  and pump signals in one acquisition (order unverified).
- Contents.xml `AcquiredTime` in a form other than the two above; `sample_info.xml` with both a Sample Name
  and a Sample ID.
- A file path (`.d/AcqData/MSPeak.bin`) instead of the `.d` directory (pwiz's `fillInMetadata` fails on it too).

## Upstream notes

- OpenARaw 2.0.0 cannot open MSScan layouts 4 and 5 (record stride detection; see the decoder table).
- openreadout-agilent-ms 0.4.0: no value defects found on these fixtures. Its `info()` transition summary
  counts 2 MRM transitions for GFb and 8 for Thyrxox where MHDAC reports 3 and 16 (it merges product m/z
  variants); not used here. The DAD signal's `.cd` device id (4) does not match Devices.xml (DAD is
  DeviceID 3), so its trace has no device name; not used here.
