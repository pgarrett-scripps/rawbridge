# reader-sciex

SCIEX WIFF input (`crates/rawbridge/src/adapters/sciex`, module `rawbridge::adapters::sciex`, feature `sciex`).

pwiz reads `.wiff` and `.wiff2` through the SCIEX WIFF SDK. The clone reads `.wiff` + `.wiff.scan` with the
open OpenReadout decoder (`openreadout-sciex` and `openreadout-core` 0.4.0 from crates.io, MIT OR
Apache-2.0: compound-file reader and stream layouts) and reconstructs what the SDK reports from the file's
streams and from msconvert 3.0.26121 output. No vendor binary, SDK or vendor API source was consulted. The
pwiz glue (`Reader_ABI`, `Reader_ABI_Detail`, `SpectrumList_ABI`, `ChromatogramList_ABI`) is ported line by
line. `crates/rawbridge/src/adapters/sciex/wiff.rs` holds every reconstructed rule, each gated to the conditions it was
observed under where those decide the data.

Decoder choice: OpenReadout is the only open decoder with validated MRM decoding (QTRAP 6500/6500+ and a
2007 ten-sample Analyst file, which is the pwiz Enolase fixture); MS-Simulation/sciexwiff covers the
ZenoTOF token codec only, so it is not used. SWATH TOF scans are read through the decoder's `Dataset` API. The decoder's own
`Dataset` API (one spectrum per cycle and Q1) does not match pwiz's model, so the reader uses its
`layout` parsers and compound-file reader directly and applies pwiz's model on top.

## Supported (verified against oracle fixtures)

Unscheduled, single-period MRM acquisitions from Analyst on QTRAP instruments, positive or negative,
one experiment or several (one record each per cycle, each experiment with its own polarity, so a
method may switch polarity between experiments), with the `.wiff.scan` beside the `.wiff` (name matched case-insensitively), any number of
samples. Output: TIC, BPC, one SRM chromatogram per transition, LC pressure and flow-rate traces; with
`--srmAsSpectra` one SRM spectrum per non-empty cycle; `--simAsSpectra` and `--acceptZeroLengthSpectra`
(both without effect on these files); `ignoreZeroIntensityPoints` on Q1 and ion trap scans (without effect, with a warning); `globalChromatogramsAreMs1Only` (pwiz reference only, the 3.0.26121
command line rejects the option).

SWATH (data-independent TOF) acquisitions, positive or negative: one period, experiment 1 TOF MS,
experiments 2..n TOF product ion with a `SWATHMethod` window table, a stored collision energy per window
(fixed, or the per-window value a rolling collision energy method stores; any spread is not reported, as
pwiz), one to three mass ranges per experiment, ZenoTOF 7600 under SCIEX OS or TripleTOF 5600/6600 under
Analyst TF. A trailing partial cycle is dropped, as pwiz does. Fixtures (public, not in the repository):
**W6** = PXD066161 `SWATH_mFPE_no_15.wiff` (+ scan, 36 MB; Analyst TF 1.8.1, TripleTOF 6600, positive, 100
variable windows, CE 22.08-68.33 by window with spread 5; PRIDE, CC0); **W5** = MTBLS851
`fresh_Mar1_neg.wiff` (+ scan, 34 MB; Analyst TF 1.6, TripleTOF 5600, negative, 48 windows, CE -45 with
spread 35, two or three mass ranges per experiment; MetaboLights). Output: one profile spectrum per index record holding data (MS1 survey, MS2 windows), ordered by time,
with scan window, isolation window, selected ion (window centre), beam-type CID and collision energy; TIC
and BPC over every index record. TOF scans are decoded by the open decoder (`rawbridge-sciex`
`SciexDataset`, TDC bins and per-scan calibration). Fixture **T** = `T24_WT_1_cj.wiff` (+ `.wiff.scan`,
495 MB; SCIEX OS 3.0.0, ZenoTOF 7600, 66 experiments per cycle, 92598 index records, 1403 cycles), not
in the repository or the parity manifest (too large); checked on oracle slices only, see Parity.

Scheduled MRM (sMRM) acquisitions: MRM experiments with the `sMRM` flag set and a detection window,
`MassRangeEx` layout, every transition named and scheduled, each sample's windows for experiment E in
`SampleDAM/sMRMPro_adwE/sMRMPro_adw_Times`. Output: TIC, BPC, one SRM chromatogram per transition holding
the records whose span meets its window (see the evidence below); with `--srmAsSpectra` (one experiment)
one SRM spectrum per cycle with every transition, as unscheduled. **P** = MTBLS14720 `e11.wiff` (+ scan,
0.6 MB; Analyst 1.7.0, QTRAP 6500+, experiment 1 negative with 78 transitions, experiment 2 positive with
2, both scheduled with stored windows; MetaboLights, CC0). Negative unscheduled MRM: **N5** = Zenodo
22807392 `Data_1_4-HNE_SWY_CRFD_20.wiff` (+ scan, 3 MB; Analyst 1.6.2, QTRAP 5500, 20 samples, 51
transitions; CC BY 4.0); **N6** = MTBLS143 `51803_R016_GL_LU_20121121.wiff` (+ scan, 4 MB; Analyst 1.6,
QTRAP 6500, 60 samples, 104 transitions). Fixture **S** = MTBLS6084 `SL_ST_Blank2.wiff` (+ `.wiff.scan`, 1.5 MB;
Analyst 1.7.2, QTRAP 6500+, 165 transitions, 120 s window, 21524 cycles; MetaboLights, CC0). Scheduled
without stored windows: **M1** = Zenodo 7845394 `QC-1.wiff` (QTRAP 6500+, 226 positive and 208 negative
transitions), **M2** = PXD005017 `Mix-moss_..._01.wiff` (QTRAP 4500, 740 transitions, 360 s window; also
`--srmAsSpectra`), **M3** = MTBLS14273 `001_Blank_1.wiff` (SCIEX Triple Quad 7500; 225 positive and 228 negative
scheduled, then 25 negative unscheduled transitions).

Data-dependent (IDA) TOF acquisitions, positive or negative: one period, experiment 1 TOF MS, experiments
2..n TOF product ion, a `DDE` method storage with an empty `SWATHMethod` table, each sample's precursors in
`DDERealTimeData`. Output as for SWATH, with each MS2 spectrum's precursor m/z from its cycle's slot, an
isolation window of the precursor m/z +- 0.5 or 1.0 (Q1 resolution), the selected ion at the precursor m/z with no charge state,
beam-type CID and the method collision energy unless it is rolling. Fixtures (public, CC0, not in the
repository): **D5** = PXD069939 `20221129_DDA_PBQC_HF75_9_uL.wiff` (+ scan, 286 MB; Analyst TF 1.8.0,
TripleTOF 5600+, 1 + 30 experiments); **D7** = PXD070374
`20260311_RD_CID_C1RB57_ClassI_CID_acc30ms_rep2.wiff` (+ scan, 256 MB; SCIEX OS 3.4.5, ZenoTOF 7600,
1 + 45 experiments, rolling collision energy); **D6** = MTBLS11360 `Col-0-1_N.wiff` (+ scan, 53 MB;
Analyst TF 1.8.1, TripleTOF 6600, negative, 1 + 12 experiments); **D8** = PXD028735
`LFQ_TTOF5600_DDA_Condition_A_Sample_Alpha_01.wiff` (+ scan, 475 MB; Analyst TF 1.7,
TripleTOF 5600, positive); **D9** = PXD028735
`LFQ_TTOF6600_DDA_Condition_A_Sample_Alpha_01.wiff` (+ scan, 1.0 GB; TripleTOF 6600, positive, 1 + 30
experiments).

MRM-triggered EPI (QTRAP IDA) on the QTRAP 5500 and 6500/6500+: experiment 1 MRM (the survey),
experiments 2..n enhanced product ion (EPI) ion-trap scans, each sample's precursors in
`DDERealTimeData`. Output: the MRM chromatograms as above, TIC and BPC over every record (EPI records:
the stored TIC, the scan's largest intensity as BPC, MS level 2), and one profile MS2 spectrum per EPI
record with data and a non-zero TIC, ordered by time: scan window = smallest mass-range start to largest
end, precursor = DDERealTimeData slot (cycle - 1) x EPI experiments + position, isolation +-0.5, no
charge state after an MRM survey unless `DDERealTimeDataEx` holds one, beam-type CID at the method CE. Points: the
grid scan's counts x segment scale, each segment ending where the next starts, m/z = grid value
rounded to 0.01, one zero point either side of every run. If the first
segment's start is stored just below a multiple of 0.001 (607.4399999999999), pwiz cuts it to three
decimals and the whole scan lies 0.001 low; `rawbridge convert` does the same (every EPI scan of E6, 112881 of
the 1062432 points of E9). The library and `rawbridge-sciex` give the stored grid values (95.76, not
95.759). **E5** = PXD009850 `B5801_rep2.wiff` (+ scan, 4.3 MB; Analyst 1.6.2, QTRAP
5500, 3 samples; PRIDE, CC0); **E6** = PXD022088 `Rcor2KOESC1.wiff` (+ scan, 2.5 MB; Analyst 1.6.3,
QTRAP 6500+; PRIDE, CC0). Every value strict.

**Enhanced MS and enhanced resolution survey** (scan type codes 15 and 12), read in one method shape:
EMS, ER, then EPI experiments, positive, on the 4000 QTRAP. EMS and ER are profile MS1 spectra without
a precursor; ER's scan window is that of its method (0-7) though its points lie around the ions it
selected. ER takes the first `DDERealTimeData` slot and `DDERealTimeDataEx` position of each cycle,
the EPI experiments the next ones; an EPI precursor has the charge state stored there, if any. ER
segments, one per ion, may overlap, coincide or lie apart; the segment rule above holds. pwiz takes the
next segment's intensity scale once a point lies above that segment's stored start, but moves on by one
segment per point only, so 145 points on 103 of 816 ER spectra have the scale of an earlier segment;
the reader does the same (`rawbridge-sciex` itself gives each point its own segment's scale). **E9** =
PXD001824 `02222013_Ecoli_MP_standardCond_chymo_wash2.wiff` (+ scan, 1.9 MB; Analyst, 4000 QTRAP, 8
experiments; PRIDE): 4287 spectra and both chromatograms strict.

Files of several acquisition methods (each sample names its own in `SampleSubtree/SampleTable`:
u16 method and sample counts at 0x28, 30-byte records from 0x30, method number at +0x16): each run
is read with its own sample's method; a sample with no scan index (`Idx`) is listed but fails to
open, as in pwiz. Single-experiment Q1 scans (MS1 profile spectra) and product ion scans (MSn,
precursor = `ExperimentHeader` fixed m/z at 0x2A, isolation +-0.5, beam-type CID at the method CE)
on the QTRAP 5500, from the same grid-scan decode as EPI; one spectrum per record with data and a
non-zero TIC; BPC = the scan's largest intensity. Unnamed transitions in the `MassRangeEx` layout
are named "Q1 / Q3" to one decimal, and MRM records of one value per transition are read in either
method shape. **E7** = MTBLS15115 `C13-AKG-NEG.wiff` (+ scan; Analyst, QTRAP 5500, 7 samples on 7
methods: 3 Q1, 2 product ion, 2 MRM; MetaboLights, CC0): every run strict, m/z exact.

**Precursor ion and neutral loss scans** (scan type codes 5 and 7), read as methods of those scans
alone, in either polarity, on the QTRAP 5500, from the same grid-scan decode. A precursor ion scan is pwiz's
"precursor ion spectrum", MS level 2, with no precursor: the `ExperimentHeader` fixed m/z (the
product ion) is the isolation window target, +-0.5, of a product. A neutral loss scan is a
"constant neutral loss spectrum", MS level 2, whose precursor has the fixed m/z (the loss) as its
selected ion m/z and beam-type CID, with no isolation window or collision energy. fileContent lists
the two spectrum types. **E8** = MTBLS143 `51803_R014_SGN_PL_20121126.wiff` (+ scan; Analyst,
QTRAP 5500, negative; 66 samples on 3 methods of 50 precursor ion experiments then one neutral loss;
MetaboLights, CC0): every run strict, m/z exact; samples 2 and 34 have no scan index and fail, as in
pwiz. **E10** = `51803_R014_SGP_PL_20121126.wiff` of the same study: positive, three periods of 1, 2 and
27 experiments, 65 samples (sample 65 has no scan index and fails, as in pwiz); 64 runs strict.

**Periods** are read for methods of precursor ion and neutral loss scans only (E10). The scan index
holds one period after the other; `PeriodStream` gives each one's planned cycles (u32 at 0x34) and
experiments (u32 at 0x4A). pwiz calls every period 1, numbers the experiments through all of them
(period 2 starts at experiment 2) and restarts the cycles; it leaves out a cut last cycle. A run that ends
before its last period has one whole cycle is refused.

`.wiff2` (SCIEX OS 2 and later, e.g. the `.wiff2` beside D7 on PRIDE) is encrypted and stays unsupported:
it is identified as "Sciex WIFF2" and refused with that reason. Convert such runs from their `.wiff` +
`.wiff.scan` when the instrument wrote both, or with the vendor's own software.

TOF product ion scans of fixed precursors, positive: one period, experiment 1 TOF MS, experiments 2..n TOF
product ion, neither SWATH windows nor a `DDE` storage. Each experiment has one precursor, the f64 at 0x2A of
its `ExperimentHeader`. Output as for IDA, with that m/z on every spectrum. **F6** = PXD002537
`20150520_MRM_HIS_AS_13_S6_240min_prop_try.wiff` (+ scan, 209 MB; Analyst TF 1.7, TripleTOF 6600, 1 + 50
experiments).

IDA on the QSTAR Elite: **Q1** = PXD001561 `110606_phosbabu_c2.wiff` (+ scan, 34 MB; Analyst QS 2.0, positive,
1 + 2 experiments). Its method has no `SWATHMethod` table, and an LC is its first device.

MRM with the scans in the `.wiff` itself: **I5** = MTBLS664
`KIT3-0-5504_1020804084_71_1_1_1_00_1020803910.wiff` (0.3 MB; QTRAP 5500, negative, 2 transitions).

## Reconstructed SDK behaviour (evidence)

Fixtures: **E** = pwiz-sciex-enolase-srm (`Enolase_repeats_AQv1.4.2.wiff`, Analyst 1.4.2, 4000 QTRAP,
10 samples, 6 transitions, `MassRange` layout); **P** = pwiz-sciex-pressuretrace-srm (`PressureTrace1.wiff`,
Analyst 1.7.0, QTRAP 6500, 1 sample, 33 transitions, `MassRangeEx` layout, two LC devices).

- **Runs.** One run per `SampleSubtree/SampleN`; sample name = first string of `SampleDABE/DATA` (E, P).
  Run id per pwiz (`<basename>-<sample name>`; E `Enolase_repeats_AQv1.4.2-20070918_En_01`, P
  `PressureTrace1-6500SysSuit1269`).
- **Start time.** `SampleTable`: u16 sample count at 0x2A, 30-byte records from 0x30, u16 sample number at
  +0, u32 local clock as Unix seconds at +0x0E, written as that clock with `Z` (all 10 samples of E, P).
  OpenReadout gives sample 1 only.
  A clock before 1990 or after 2037 gives no start time and a warning; pwiz writes
  1970-01-01 or 1961 for such values.
- **Instrument.** Model from the text after `Mass Spectrometer:` in the sample's own `Log`, up to the next comma
  or colon, not from the `Component ID` beside it (changing only that one changes nothing in pwiz); serial from
  `Serial Number` of the same line, "N/A" without one. Source is always ESI (pwiz passes IonSpray). See
  "Instruments".
- **Targets.** Q1/Q3 as the shortest decimal of the stored f32 (580.31; isolation window targets, ids, SRM
  m/z arrays, E and P); CE as the f32 widened to f64 (`26.39999961853`, P). The record's fourth value:
  `MassRange` layout -> start = end = value, dwell -1 ms (E: `start=100 end=100`, `MS_dwell_time` -0.001);
  unscheduled `MassRangeEx` layout -> dwell in ms, no start/end (P: 20 -> 0.02). Unnamed transitions in the
  `MassRange` layout are named `Q1 / Q3` to one decimal (E: `580.3 / 674.4`); scheduled ones too (`173.0 / 131.0`).
  A transition without a CE has no `ce=` in its id and a collision energy of 0.
- **Cycles.** `MassRange` cycles hold n values (E); `MassRangeEx` cycles hold 2n values, the first n zero (P,
  zero-run encoded). Any other count, or a non-zero leading half, fails closed.
- **TIC** = scan index TIC (E: equals the sum of the cycle); **BPC** = largest transition value of the cycle
  (E, P); `ms level` 1; times = index ms / 60000.
- **SRM chromatograms.** `MassRangeEx`: every cycle (P). `MassRange`: the zero cycles before the first
  non-zero value are dropped; a series whose first value is non-zero instead drops the zero cycles after its
  last non-zero value (E: 60 transitions, 58 of the first kind, 2 of the second, s1 t1 and s8 t1). An
  all-zero series is an empty chromatogram.
- **SRM spectra** (`--srmAsSpectra`). One per cycle with a non-zero value, id
  `sample=S period=1 cycle=C experiment=1`, MS level 1, scan window 0-0, centroid, no precursor, all
  transitions (zeros included) with m/z = Q3, base peak m/z = position of the first largest value,
  TIC = sum (E all samples, P).
- **LC traces.** `Devices/Device_K/{Channel,DevData}` channels numbered across devices; pressure and flow
  channels written unscaled with pwiz's units (pascal, microliters per minute; the file says psi and nL/min),
  time = index / rate (P: 2 Hz, 1148 and 3508 points).
  The library gives the same numbers with the unit the file states (`Run::chromatograms`).
- **SWATH method (T).** `MethodSubtree/Method1/DeviceMethod0/SWATHMethod`: u16 window count at 0x26, then
  from 0x28 one 20-byte record per window (f64 start, f64 end, f32 collision energy spread); the same values
  as the sample log's "SWATH Exp" table. pwiz reports the isolation window target as the window centre with
  equal lower/upper offsets (403.0 +- 3.5 for 399.5-406.5) and the selected ion at the centre, no charge.
  The f64 at 0x2A of `ExperimentHeader` is not that centre (W5: 69.015 for 65-90; W6: 401.269 for 399.5-408.2).
- **SWATH scan window (T).** `ExperimentHeaderEx` f64 at 0x42 and 0x4A (TOF MS 400-1500, product ion
  140-1750); the `MassRangeEx` first mass (380, 123) is not the scan window.
- **SWATH spectra (T).** Index records with no data (byte length 0, TIC 0; 27655 of 92598) are not
  listed: 64943 spectra. Id `sample=1 period=1 cycle=C experiment=E`, preset scan
  configuration E. TIC, base peak intensity are the index record's; base peak m/z is the record's TDC bin
  through the scan's calibration. Arrays are the decoder's profile (non-empty TDC steps with an empty step
  on either side of each run) without the zero counts before the first point and after the last (spectra of
  one count have one point). Collision energy is the experiment's `CE` (19-35 eV); activation beam-type CID.
- **SWATH chromatograms (T).** TIC and BPC hold every index record, empty ones included (92598 points), with
  the record's TIC / stored base peak intensity and the experiment's MS level.
- **Instrument (T).** Log line `Component Id: ZenoTOF 7600 System` (SCIEX OS spells `Id`) -> ZenoTOF 7600,
  serial from the same line.
- **Mass spectrometer's device (Q1).** The method's experiments are in the first `DeviceMethodN` that has a
  `Period0`: `DeviceMethod0` in every other fixture, `DeviceMethod1` in Q1, whose `DeviceMethod0` holds an LC.
- **Mass ranges of Analyst QS (Q1).** One `MassRangeN` storage per range, with each parameter in
  `CompoundDepParams/ParameterK/ParameterData`. Only `CE` of the first range is used (0 in Q1, so none is
  reported; Q1 edited to 35 in the first range and 20 in the second gives 35, as pwiz).
- **Fixed precursors (F6).** pwiz: isolation window target = selected ion m/z = the header's value, offsets by
  the Q1 resolution (0.5), beam-type CID, the method's `CE` as the f32 widened (22.39999961853).
- **Scans in the `.wiff` (I5).** Without a `.wiff.scan`, `SampleSubtree/SampleN/Scan` holds the sample's scans; the
  index's offsets count from the end of its 32-byte preamble. pwiz lists one source file then. TOF data in such a
  stream are read the same way, which no fixture shows.
- **IDA method (D5, D6, D7).** `DeviceMethod0/DDE` storage present; `SWATHMethod` has no windows (38 bytes
  ending before the count on D5 and D6, 40 bytes with count 0 at 0x26 on D7). Product-ion experiments may hold
  several mass ranges (two on D5 and D6), all with the same `CE`; the collision energy spread (`CES` 5 on D5,
  15 on D6) is not reported. MS1 may hold several mass ranges (three on D6); the scan window is
  `ExperimentHeaderEx` as for SWATH (D5 400-1250 and 100-1500, D6 40-1000, D7 100-1800).
- **IDA precursors (D5, D6, D7).** `DDERealTimeData`: after the stream preamble, 32-byte slots, one per cycle
  and product-ion experiment, slot = (cycle - 1) x products + (position - 1), f64 precursor m/z at +0 (the
  decoder's rule). pwiz: isolation window target = selected ion m/z = that value, lower and upper offsets
  0.5 on every MS2 spectrum of every slice; no charge state (none of the files has `DDERealTimeDataEx`,
  where the decoder reads charges).
- **IDA collision energy.** The method `CE` as an absolute value (D6: method -30, pwiz 30); a method `CE` of 0
  (D7) is a rolling collision energy, reported as none.
- **IDA partial cycle (D6).** An acquisition that stops mid-cycle (D6: 13768 index records, 1059 whole cycles
  of 13 plus one MS1) loses the partial cycle: pwiz lists neither its spectrum nor its TIC/BPC points (TIC
  13767 points, last spectrum cycle 1059, 8489 spectra). The library counts the left-out scans that hold data
  in `ReadReport::excluded`.
- **TOF bin step (all TOF fixtures).** TDC bins per stored step: u16 at 0x38 of `ExperimentHeaderEx` (4 on
  the TripleTOFs, 8 on D7). The u16 at 0x3A is 0, or 1 on D9; its meaning is unknown. Until 2026-12-21 the
  two were read as one u32, D9's 65540 was taken as implausible and replaced by 1, and every m/z of D9 was
  silently compressed. Any step from 1 to 256 is now accepted, of which 4 and 8 are
  checked against pwiz; the file is refused when the step is absent, 0 or above 256, or the u16 at 0x3A is
  above 1.
- **Isolation width (IDA, EPI, product ion and precursor ion scans).** pwiz's offsets follow the quadrupole's
  resolution setting in `ExperimentHeader`, a u16 for Q1 at 0x3A and Q3 at 0x3C: 0.5 at 1 (every other
  fixture), 1.0 at 0 (**D10** = PXD015129 `naive_esp_f28.wiff`, + scan, 82 MB; Analyst TF 1.6, TripleTOF 5600,
  1 + 20 experiments; all 6268 spectra, TIC and BPC equal pwiz). Until 2026-12-21 it was not read and 0.5 was
  reported always. 0.25 at 2 and 2.0 at 3 (E6 edited; Q3 the same, E10 edited). For any other setting pwiz writes -0.5; the
  reader leaves the offsets out with a warning. A precursor ion scan depends on Q3.
- **No silent defaults (2026-12-21).** Also refused rather than replaced: a TOF scan without its own
  `TOFCalibrationData` record (the default at the stream's head was used; no scan with data needs it in any of
  the eight TOF files on disk, 362662 scans, and the two differ), a `MassRangeExEx` of a scheduled experiment that is not one
  30-byte record per transition (the method's window was used), and an `sMRM`, `DynaMRM`, `MassRangeExEx` or
  `DDERealTimeDataEx` stream that is present but unreadable (it was taken as absent).
- **TOF base peaks, from the index or from the data.** Each index record stores a base peak intensity and
  position (TDC bin). If the first record of an experiment stores an intensity above 0 with position 0, pwiz takes the
  base peaks of that experiment from the spectra, otherwise from the index. It shows in two places.
  - *BPC of records without data.* Many files store intensity 1 there. From the spectra it is 0 (D5, D6, D8, D9,
    D10, whose first records are such records), from the index it is the stored value (D7: 1 in the last cycle; T).
    **B5** = MSV000079132 `130204_0004_D689_OC_rep2.wiff` (+ scan, 497 MB; TripleTOF 5600, 1 + 30 experiments) has
    both: 1 at 9184 records of experiments 2 and 3, 0 at 155482 of the others.
  - *Base peak m/z of records with data and position 0*, which have their largest count at the first point. From
    the spectra it is that point's m/z (W5, W6, D5, D6, D10, F6: 22936 spectra), from the index it is (a * t0)^2, the m/z
    of TDC bin 0 under the scan's calibration (W6: 1.03101711142e-04; W5, D8, F6, Q1: 33358 spectra).

  Until 2026-12-26 the reader went by the writing software and by the first record's position alone, which gave B5's
  BPC and three of Q1's base peak m/z wrong.
- **Negative polarity (D6).** `negative scan` on every spectrum; the TIC and BPC carry no polarity, as for
  positive files.
- **Negative MRM (N5, N6, P).** Ids start `- SRM SIC`, chromatograms carry `negative scan`, and the
  collision energy is the magnitude of the stored negative value (`ce=50` for -50).
- **Several MRM experiments (P).** Index record i belongs to experiment i mod n. pwiz keeps the records
  of an experiment with nothing scheduled in a cycle (no data, the previous record's time; P: 2078 of
  4195; TIC 0) and drops a trailing partial cycle (P: TIC 4194 points). Chromatograms go experiment by
  experiment, transitions numbered within each (`experiment=2 transition=1`). A record may hold n values
  rather than 2n (P, experiment 2). `--srmAsSpectra` on several experiments fails closed (unverified).
- **Scheduled SIC membership (S, P).** A record of experiment e stands for the time from the midpoint with
  e's previous record to the midpoint with its next (open at the run's ends); it is in a transition's SIC
  when that span meets the stored window, both ends included. This gives every SIC of S (where the record's
  own time inside the window gives the same points) and of P (where the record's own time misses one
  point on 27 of 80). Files whose samples store no windows follow the next rule.
- **Scheduled SIC without stored windows (M1, M2, M3).** `sMRMEX` u32 at 0x24 is 0, or the stream is absent;
  it is 1 on S and P, which store them. The window is the expected time -+ half the transition's own width
  (`MassRangeExEx`, else the `sMRM` window), and the SIC runs from the first to the last record that meets it
  (span rule above) or holds counts for the transition. A transition without any count starts at the first
  record (4 of the 1627 scheduled ones). A record at time 0 is left out (M3, 2 transitions). The id's start and end always
  use the `sMRM` window, even where the transition's own differs (M3: 300 s own, 40 s in the id). `sMRMEX`
  above 1 means the same as 1; with 0 pwiz leaves windows a sample stores aside. An unscheduled experiment may follow (M3).
- **Q1, Q3 and expected times (all MRM).** pwiz reports the stored f32 to floor(log10(2^24 / x)) decimals, rounded
  half up one decimal at a time from two further. Exact on all 4100 Q1/Q3 and 1872 windows of six files; the
  shortest decimal used until 2026-12-21 was up to one unit off in the 4th or 5th decimal.
- **Scheduled MRM Pro windows (P).** Each transition's own detection window (s) is an f64 at offset 2 of
  its 30-byte `MassRangeExEx` record (P: 60 to 1200 s; pwiz "start=0.6 end=1.6" for RT 1.1 and 60 s,
  "start=-0.05 end=1.95" for 0.95 and 120 s). 0 there (S) means the experiment's `sMRM` window.
- **TOF calibration, own or file-level.** `TOFCalibrationData` holds a file-level (a, t0) at 0x20, a flag
  (u32 at 0x30), a record count (u32 at 0x34) and per index record its own (a, t0) and a flag. The own pair counts
  only if both flags are 0, the record is within the count and its a is positive; else the file-level pair
  does. Until 2026-12-22 the reader used the own pair always, so a file with a flag set would have been read with its
  original m/z and no warning. Found by editing D6 and converting it with pwiz (`sciex_dda.rs`
  `file_level_tof_calibration`). In the 15 TOF files at hand no scan with data has a flag, and only one, in a cut last cycle, lacks its own pair.
- **SWATH collision energy (W5, W6).** The window's CE parameter as stored, magnitude for negative mode
  (W5: -45 -> 45; W6: rolling CE stores 22.079311 for window 1, which pwiz writes as the f32 widened, 22.07931137085). The `SWATHMethod`
  and mass-range spreads are not reported.
- **Instruments.** The name maps to a pwiz model by the fragments it holds, compared in upper case without
  spaces, in a fixed order (`MODEL_FRAGMENTS` in `wiff.rs`): so `TripleTOF 5600+` and `Triple TOF 5600` are a TripleTOF
  5600, `TripleTOF 6600+` a TripleTOF 6600, `ZenoTOF 7600+ system` a ZenoTOF 7600, `X500 QTOF System` an X500R QTOF,
  `QTRAP 6500+` a QTRAP 6500, `SCIEX Triple Quad 7500` a Triple Quad 7500. The order was found by writing 96
  names into the log of MTBLS14720 `e11.wiff` and converting each copy with msconvert 3.0.26121; no vendor or
  pwiz vendor-API source was read. It keeps pwiz's odd results: `QTRAP 4000` is an API 4000, `Triple Quad 3500` an API
  350, `QTRAP 7500` the generic Q TRAP. A name pwiz does not know (`X500R QTOF`, `ZenoTOF 8600`, `SCIEX 7500+
  System`) is an error of the run in `rawbridge convert`, as in msconvert, unless `--ignoreUnknownInstrumentError`
  is given; the library, and convert with that option, warn and write "Applied Biosystems instrument
  model". A log that names no mass spectrometer is no error, also as in pwiz.
  The model decides nothing else: all 80 copies whose name pwiz knows have the same spectra and chromatograms.
- **Scheduled MRM targets (S).** `sMRM` u32 at 0x24 = 1, detection window (s) u32 at 0x28 (120). The
  `MassRangeEx` fourth value is the expected retention time; pwiz reports start/end = expected time -+ half
  the window ("start=6.7 end=8.7" for 7.7) and dwell time -1 (`MS_dwell_time` -0.001).
- **Scheduled MRM chromatograms (S).** Cycles still hold 2n values. An SRM chromatogram holds the cycles
  whose time lies in the sample's stored window for the transition (`sMRMPro_adw_Times`, (start ms, end
  ms) per transition), both ends included, even a cycle with TIC 0 at a window's exact edge (17 of the 165
  transitions; the decoder's spectra leave that cycle out); e.g. transition 0: 281 points, 6.7032-8.7029
  min. TIC and BPC as unscheduled `MassRangeEx` (21524 points).
- **Sample blocks.** `SampleSubtree/SampleIdxTable`: from 0x20 one 16-byte record per sample, its number (u32) and
  where its block starts in the `.wiff.scan` (u64). It agrees with the end of the previous sample's data in all files
  at hand, and still holds when that sample's index is missing. An index that does not cover its block to the
  last byte (none of over 30 files) gives a warning.
- **Source files.** `WIFFSCAN` named `<wiff name>.scan` as pwiz does; when the file on disk differs in case
  (E) the reader supplies its SHA-1.

## Odd files

What the spectra do not need never refuses a run. Each row was found by changing that one thing in a copy of
a public file and converting the copy with msconvert 3.0.26121; the copies and its output are the fixtures of
`edited_files_match_msconvert`, `edited_tof_files_match_msconvert` and `edited_files_read_with_a_warning`
(`crates/rawbridge/tests/sciex_round2.rs`), under `~/Data/public/rawbridge/sciex/edited/`.

| In the file | Reader | msconvert |
| --- | --- | --- |
| no log, or no mass spectrometer in it | model unknown, warning | the same, no warning; without a log, on one of two files, another model than with it (Triple Quad for QTRAP 5500) |
| an empty log stream | the same | the run fails |
| a sample storage the reader does not know (diode array data) | read without it, warning | reads what it knows (TWC chromatogram) |
| samples of different instruments | each run has its own | the same |
| one sample without an index, with an empty one, or naming a method that does not exist | that run fails, the others are read | the same |
| a sample index cut short | read to there, warning | that run fails |
| scan file cut short | the runs past the end fail | the same |
| an MRM cycle without data | zeros | the same |
| a transition without a name, collision energy, dwell time or retention time, or with a parameter that is no number | `Q1 / Q3`, CE 0, 0, window around 0, ignored | the same |
| no stored windows where the method announces them | the method's windows, warning | the same, no warning |
| fewer stored windows than transitions | the run fails | the same |
| mass ranges with different collision energies, one of 0, or none | the first one's; none written | the same |
| EPI charge states after an MRM survey | written | the same |
| EPI charge table cut inside its last record (PXD001824 less one byte) | the charges of the whole records, warning | the same, no warning |
| EPI charge table that ends at an earlier record | the same | the run fails |
| LC trace in another unit or at another rate, or with a cut last row | written as stored; the cut row is dropped | the same |
| LC device without channels or data | its traces are left out, warning | the conversion fails |
| no sample name | empty, warning | the file fails |
| a start time that is no plausible date | none, warning | 1970 or 1961 |
| an unknown quadrupole resolution setting | no isolation width, warning | -0.5 |

## Fails closed

| Input or mode | Message names |
| --- | --- |
| `.wiff2` (identified as "Sciex WIFF2") | encrypted, not read |
| `.wiff` without `.wiff.scan` and without a `Scan` stream | missing companion |
| more than one period, except of precursor ion and neutral loss scans; a run without a whole cycle of the last period | period count / scan type / sample |
| a file of several acquisition methods whose `SampleTable` counts other methods than there are | SampleTable |
| TOF product ion scans that are neither SWATH nor data-dependent and have no precursor m/z in their header | the experiment |
| a single experiment other than MRM, Q1 or product ion scan, or a multi-experiment method other than TOF MS + TOF product ion, all MRM, MRM then EPI, precursor ion and neutral loss scans alone, or EMS, ER, then EPI (Q3, SIM; other methods with EMS or ER) | scan type code |
| precursor ion or neutral loss scans mixed with other scan types | method shape |
| EPI after a scheduled MRM survey; more than one EPI experiment after an MRM survey; more than one MRM experiment unless all are scheduled; `srmAsSpectra` on negative-polarity MRM | method shape / setting |
| `globalChromatogramsAreMs1Only` with Q1, EMS or ER scans; `srmAsSpectra` with EPI | setting |
| SWATH: window count not one per product-ion experiment, no mass range | the experiment / window |
| SWATH: `ignoreZeroIntensityPoints`, `acceptZeroLengthSpectra`, `globalChromatogramsAreMs1Only` | the setting |
| TOF: experiments of different polarities (polarity switching); IDA: no `DDERealTimeData`, no whole cycle | the experiment / sample |
| unknown polarity code | polarity code |
| `DynaMRM` flag; `sMRM` flag other than 1 or without a window; scheduled MRM in the `MassRange` layout | scheduled MRM |
| `srmAsSpectra` on several MRM experiments | srmAsSpectra on several MRM experiments |
| several MRM experiments in the `MassRange` layout | the layout |
| an instrument name pwiz does not know, in `rawbridge convert` without `--ignoreUnknownInstrumentError` | the name |
| an index with part of a record, scans past the end of the `.wiff.scan`, a sample's block not where `SampleIdxTable` says, a damaged compound file | sample |
| `srmAsSpectra` with `acceptZeroLengthSpectra` or `ignoreZeroIntensityPoints`; `adjustUnknownTimeZonesToHostTimeZone=false` | the setting |

A failing sample fails its own run only; `rawbridge convert` writes the others, as pwiz does.

## Parity

QTRAP scans, 2026-12-22: `sciex_round2.rs` diffs every run of E5, E6, E9 and E10 strictly, with no m/z allowance (the
0.002 allowed until then is gone); `rawbridge-robustness` mutates E9 and E10.

Round 2 batch 2, 2026-12-21: `sciex_round2.rs` also diffs every run of E7 (7 methods) strictly, and tested then that MTBLS143 SGN (precursor ion / neutral loss methods of 51 experiments) failed closed; it is read since the precursor ion / neutral loss change below.

Precursor ion / neutral loss, 2026-12-21: `sciex_round2.rs` diffs every run of E8 (64 runs) strictly, checks samples 2 and 34 fail, and tested then that the SGP file was refused; `rawbridge-robustness` mutates E8.

Round 2 batch 2, 2026-12-21: `sciex_round2.rs` diffs every chromatogram and spectrum of E5 (3 samples)
and E6 against the default conversion with an m/z bound of 0.002 (largest |m/z diff| printed: E5
1.1e-13, E6 0.0010); PXD001824 (4000 QTRAP, EMS/ER/EPI) was tested then to fail closed.

Round 2, 2026-12-21: `crates/rawbridge/tests/sciex_round2.rs` diffs, strict as below, oracle slices of W6
(`index 0-299`, `40000-40299`, `87570-87869`, the tail: 87870 spectra) and W5 (`0-299`, `30000-30299`,
`59164-59463`, the tail), and the whole default conversion of every sample of N5 (20), N6 (60) and P;
`sciex_scheduled_mrm.rs` adds S with `--srmAsSpectra` (2800 spectra). QC-1 and MTBLS14273 are tested to
fail closed. Oracle output under `<accession>/oracle/default-<stem>/` and `index-A-B/`.

All cells tier A (msconvert-rs candidate vs oracle, 2026-12-16); the image's `msdiff` agrees on all 75 output
files, and `msc-msdiff --strict` reports no spectrum or chromatogram differences:

| Fixture | default | 32-zlib-noindex | srmAsSpectra | simAsSpectra | acceptZeroLength |
| --- | --- | --- | --- | --- | --- |
| pwiz-sciex-enolase-srm | A | A | A | A | A |
| pwiz-sciex-pressuretrace-srm | A | A | A | A | A |

SWATH (T, ZenoTOF 7600), 2026-12-18: the oracle run on slices only (`--filter "index 0-299"`, `"index
32000-32299"`, `"index 64700-64999"`), the candidate (`msconvert` built from `rawbridge-cli`) on the same
slices, `msc-msdiff --strict`: no spectrum or chromatogram differences on any slice (the only difference is
`sourceFile/@location`, which depends on the mount point). Slices: 300, 300 and 243 spectra (4 MS1 + 296 MS2,
4 + 296, 2 + 241); the tail slice ends at spectrum 64942 in both, so both list 64943 spectra. Base peak m/z text differs in the 15th significant digit on a
few spectra, and the m/z of the empty steps at the 1e-10 relative level (within tier A precision).

IDA and scheduled MRM, 2026-12-20: the oracle on slices of D5 (`index 0-299`, `30000-30299`), D7 (`0-299`,
`20000-20299`), D6 (`0-299`, `3000-3299`, `8190-8499`, the tail: 8489 spectra in both), D8 (2026-12-21:
`0-299`, `15000-15299`, `29200-29499`, the tail: 29486 spectra in both), D9 (2026-12-21:
`0-299`, `30000-30299`, `61200-61999`, the tail: 61444 spectra in both; and by a script 2100 spectra, 100
from every 3000 of the run, 174 of them MS1: same points and intensities, m/z within 1e-10 relative) and the default
conversion of S. `crates/rawbridge/tests/sciex_dda.rs` and `sciex_scheduled_mrm.rs` diff the reader's
`MSData` against each oracle file with `msc-diff` in strict mode (versions and data processing ignored):
run id, start time, instrument configuration, every chromatogram (TIC, BPC, LC traces, 165 SRM) and every
spectrum of each slice agree. The inputs and oracle files live under `~/Data/public/rawbridge/sciex/`
(not committed; the tests skip when they are missing). The candidate binary was not run through
`parity/parity` on these inputs.

pwiz-sciex-pressuretrace-srm and the `sciex-srm` cells are not yet in `parity/fixtures.toml` (proposed to
the coordinator):

```toml
[[fixture]]
id = "pwiz-sciex-pressuretrace-srm"
path = "${PWIZ}/pwiz/data/vendor_readers/ABI/Reader_ABI_Test.data/PressureTrace1.wiff"
sha256 = "61c9ddeadc6a6e243a42e071b0b58ad8358a7522b4507643f2ae3722006f2374"
size = 344064
vendor = "sciex"
input_format = "sciex-wiff"
mode = "QTRAP 6500 SRM with LC pressure/flow traces (companion .wiff.scan)"
licence = "Apache-2.0 (ProteoWizard repo at ed8dc8a); data contributed by labs/vendors, provenance unstated; fetched/extracted locally, never committed"
cellsets = ["vendor", "sciex-srm"]
tags = ["pwiz-corpus"]

[cellset.sciex-srm]
cells = [
  { id = "srmAsSpectra", args = ["--srmAsSpectra"] },
  { id = "simAsSpectra", args = ["--simAsSpectra"] },
  { id = "acceptZeroLength", args = ["--acceptZeroLengthSpectra"] },
]
```

(and `"sciex-srm"` added to pwiz-sciex-enolase-srm's cellsets).

Reference tests (`crates/rawbridge/tests/sciex_reference.rs`, port of `Reader_ABI_Test.cpp`) reproduce the pwiz
references for all ten Enolase samples, Enolase sample 4 `srmAsSpectra` (first 101 spectra), PressureTrace1
default and `globalChromatogramsAreMs1Only`. The two `.wiff2` cases (`swath.api.wiff2` with peakPicking,
`7600ZenoTOFMSMS_EAD_TestData.wiff2`) cannot be reproduced and are tested to fail closed.

## Decoder notes (for upstream)

- `MassRangeEx` fourth value: openreadout-sciex 0.4.0 reads it as `expected_rt_min`; on P (unscheduled,
  `sMRM` flag 0) it is 20.0 for all 33 transitions and the oracle reports it as the dwell time
  (`MS_dwell_time` 0.02 s, no start/end).
- `MassRange` fourth value: the decoder labels it `dwell_ms` (100 on E); the oracle reports it as the target
  start and end time (`start=100 end=100`) with dwell -0.001 s.
- Acquisition start: the decoder gives sample 1 only (`started_at`); E samples 2-10 are in `SampleTable`
  records 2-10 (e.g. sample 2: decoder none, oracle 2007-09-18T22:56:59Z).
