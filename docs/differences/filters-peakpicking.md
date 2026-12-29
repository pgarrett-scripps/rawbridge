# peakPicking filter (rawbridge-filters `spectrum/peak_picking`)

Append-only. One entry per difference: what differs, measured effect, cause.

Parity measured 2026-12-16 on the 12 pwiz-corpus mzML fixtures (`pwiz-mzml-*`) x cells `filter-peakPicking-localmax` (`peakPicking false 1-`), `filter-peakPicking-cwt` (`peakPicking cwt msLevel=1-`) and `filter-peakPicking-vendor` (`peakPicking vendor msLevel=1-`), against the cached oracle outputs. The candidate was this branch merged locally with `clone/s1-mzml-read`. All 36 cells: same spectra, same peak counts (for example LTQ Velos: 196975 local-maximum peaks, 32832 CWT peaks), m/z and intensity arrays bit-identical (maximum relative error 0), and `msc-msdiff --strict` equal apart from the source file entry for the re-read file itself. The only harness difference was the known `sourceFile/@location` POSIX path (see `mzml-read.md`).

- **`vendor` returns stored centroids, never computed ones (2026-12-21).** pwiz uses the vendor DLLs when the list directly below the filter is a vendor reader's list (modes 1-7 and 9) or the lockmass refiner (mode 8). Here a reader list registered with `register_stored_centroids` returns the centroids stored in the file, and the processing method has pwiz's vendor name. Profile spectra without stored centroids, and every other list, get the default open picker (`DEFAULT_PICKER`, local maximum window 3) under its own name, with `no stored vendor centroids available to this filter; using local maximum peak picker` once on stderr. pwiz always writes the vendor name, also where it falls back to its own picker. In a file with both kinds the processing method names both and each open-picked spectrum has the userParam `peak picker`. pwiz's own warnings (`vendor centroiding requested but not available`, "not the first filter") are not printed. `true`/`false`/no type all run local maximum. Per vendor: [DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking).
- **Vendor list returns no arrays below full detail.** When a vendor list returns a profile spectrum without arrays (detail level below FullData), pwiz re-fetches `inner->spectrum(index, true)` but keeps its iterator into the released spectrum's cvParams, so the profile term is overwritten in a freed object. Here the term is looked up again in the re-fetched spectrum. Effect: none for conversions, which request full data.
- **One-sample profile spectra.** pwiz `ZeroSampleFiller` reads one element past the end of the arrays when a non-zero sample has no neighbour (a one-sample array, or a non-zero last sample after a failed fill). The value it reads is undefined. Here a missing neighbour reads as 0. Effect: a one-sample profile spectrum gives no local-maximum peak. pwiz's output for that case is undefined and was not measured.
- **Profile term in a non-last referenceableParamGroup is an error.** When the profile term sits in a param group, pwiz copies the group's cvParams onto the spectrum and calls `boost::range::remove` on `paramGroupPtrs` without erasing. With that group last (the usual case) the reference stays, and this is ported. With a later group, pwiz leaves a null group pointer, which the writers cannot handle. Here that case fails the spectrum with a runtime error. Cause: fail-closed policy.
- **Profile spectrum without m/z or intensity array is an error.** pwiz dereferences a null array pointer (crash). Here the spectrum fails with a runtime error.
- **m/z or intensity array after the second binary data array is an error.** pwiz erases extra arrays of the m/z array's length from index 2 on, which can erase the array it then picks from (dangling reference). Here that layout fails the spectrum with a runtime error. Arrays at index 0 and 1 (every mzML writer's layout) are handled as in pwiz.
- **Several profile terms on a centroid spectrum.** For a spectrum declared centroid, pwiz runs `remove_if` and then a single-element `erase`, which leaves stale elements behind if there is more than one profile term. Here only the first profile term is removed. Effect: none for real data, which has at most one such term.
- **Vendor cells (`vendor-peakpicking` cell set).** Tiers per file are in [DIFFERENCES.md](../DIFFERENCES.md#vendor-peak-picking) and [matrix-cells.md](matrix-cells.md). Waters HDMSe: pwiz falls back to the local maximum picker for ion mobility spectra (warning printed by both); the picked peaks differ on 150 of 400 spectra because the Waters reader's profile m/z values differ from pwiz's by up to 1e-7 relative (inside the 1e-5 Waters tolerance, so `default` is tier A), and the zero-sample filler in the local maximum picker depends on m/z spacing. Feeding pwiz's own profile output through the clone's local maximum picker reproduces the oracle's peaks on all 400 spectra, so the picker is exact; the fix belongs to the Waters reader.
- **Vendor cells, rerun 2026-12-21 with stored centroids (68 cells: 15 B, 15 A, 38 fail).** For `peakPicking vendor`, `vendor msLevel=1-` and `vendor msLevel=2-`: tier B Thermo bsa-ft-hcd, bsa-ft-etd, ft-hcd-msx, isolation-offset, source-cid; tier A Bruker tsf-urine-neg, tsf-maldi, pasef-6frames, prm-pasef and Shimadzu qtof-neg. Bruker diapasef has the same spectra as pwiz and fails on one `WindowGroup` digit, as in its `default` cell. No stored centroids, so the open picker ran: Thermo it-hcd-sps and ltqvelos (ion trap), Bruker baf-csi, Waters mse-short, dda-isolationwindow, hdmse-short. The 17 `peakPicking true` cells stay below tier A by decision. Against the entry above: source-cid is new, no cell of a listed vendor is lost except the `true` cells and baf-csi `msLevel=2-` (nothing is picked there; only the picker name differs).
- **CWT: a peak at the signal to noise limit can depend on the last bits of its m/z.** On `timsTOF_autoMSMS_Urine_50s_neg.d` (TSF, 50 spectra) `peakPicking cwt` gives one peak fewer than msconvert 3.0.26121: m/z 1090.0556, intensity 28, in frame 46. The reader's m/z differ from pwiz's by about 1e-15 relative, which decides whether a point at the edge of the wavelet's window counts: signal to noise 1.0115 with pwiz's m/z, 0.9723 with ours, at a limit of 1.0. On msconvert's own profile the picker gives msconvert's peaks in all 50 spectra.

## Gaussian fit picker (extension)

`--filter "peakPicking gaussian [snr=<x>] [valley=<x>] [intensity=area|apex] [msLevel=<ms_levels>]"`
runs rawbridge's own picker. It is opt-in and not in pwiz: pwiz does not know the name `gaussian` and
runs its local maximum picker for it. The pwiz help text is unchanged. In the library:
`peak_picking.algorithm = "gaussian"`, with the defaults below.

- **m/z**: apex of the Gaussian through the highest sample of a peak and its two neighbours (Cox and
  Mann 2008, Nat Biotechnol 26:1367). A peak with no nonzero neighbour on one side gets the
  intensity-weighted mean of the samples there are; a flat top of three or more equal samples its middle.
- **`intensity`** (default `apex`): `area` is the sum of the peak's profile samples, `apex` the highest
  sample. A sample between two peaks counts half for each.
- **`snr`** (default 0): peaks whose highest sample is below `snr` times the noise are dropped. Noise is
  the median of the nonzero samples in a 200 m/z window. 0 keeps every peak.
- **`valley`** (default 1, range 0 to 1): two neighbouring maxima merge when the lowest sample between
  them is above `valley` times the lower maximum. 1 never merges.

The processing method records `Gaussian fit peak picker` and the three settings.

**Superseded by round 2 (2026-12-24), below.** Round 1 benchmark, kept for the record: it did not beat
local maximum on every held-out file
(2026-12-21, sage-plus branch `bench/peak-picker`, `benchmarks/peak_picking/README.md`; rule and
18-setting grid fixed before the first run, defaults selected on the tuning file, held-out files
searched once; target PSMs at 1% FDR against local maximum, 95% interval):

| File | Use | PSMs, difference | Peptides, difference |
| --- | --- | ---: | ---: |
| SCIEX TripleTOF 6600 | tuning | -13 (-85 to +63) | |
| Q Exactive | held out | +102 (+43 to +164) | +42 (+1 to +56) |
| Waters Xevo | held out | -11 (-26 to +27) | -7 (-11 to +6) |

On the Q Exactive file it is level with the centroids the instrument stored (20939 and 20933 PSMs).
A noise floor lost PSMs on the tuning file: `snr=1 valley=0.9 intensity=area` 253, `snr=3` 1095 to
2070.

m/z check (2026-12-21, run by hand, not in the repository): PXD007058
`SF_200217_pPeptideLibrary_pool1_HCDOT_rep1.raw`, every fifth scan, picked peaks against the centroids
the instrument stored (nearest within 10 ppm):

| Picker | MS level | Stored | Picked | Stored peaks found | Median absolute m/z error (ppm) |
| --- | --- | ---: | ---: | ---: | ---: |
| local maximum | 1 | 499691 | 499691 | 100.00% | 1.534 |
| gaussian, defaults | 1 | 499691 | 499691 | 100.00% | 0.071 |
| gaussian `snr=1 valley=0.9` | 1 | 499691 | 404561 | 80.98% | 0.067 |
| local maximum | 2 | 66968 | 66968 | 99.98% | 2.330 |
| gaussian, defaults | 2 | 66968 | 66968 | 100.00% | 0.111 |
| gaussian `snr=1 valley=0.9` | 2 | 66968 | 53385 | 79.72% | 0.105 |

`snr=1` drops about 20% of the peaks this instrument stores.

## Ion mobility of picked peaks (library only)

pwiz removes every per-point array of a spectrum it picks, without a warning, so combined ion mobility
spectra lose their drift times (measured with msconvert 3.0.26121 on Agilent, Waters and Mobilion files;
combined Bruker TDF frames are centroided and never picked). `rawbridge convert` does the same. The library
keeps them:

- **`local_maximum`**: every nonzero peak is an unchanged point of the profile, so it has that point's ion mobility. A
  zero the picker inserted has that of the point next to it.
- **`gaussian`**: the ion mobility of the peak's highest point.
- **`cwt`**: none. It sorts the points of all scans by m/z and adds up equal ones before it picks. One warning per run.
- SONAR's and Synchro-PASEF's quadrupole range of each peak (`Spectrum::quadrupole_range`) is kept and left out as the ion
  mobility is.

m/z and intensities equal `rawbridge convert`'s. That includes Mobilion's: its combined arrays have no zeros between
scans, so msconvert loses a peak where two scans meet (140 of 27,338 nonzero peaks of `ccs.mbi`, against picking
each scan by itself). On the Agilent and Waters files both ways give the same nonzero peaks.

## Which picker to use (round 2 benchmark, 2026-12-24)

Held-out runs, target PSMs at 1% FDR against local maximum, Bonferroni intervals; sage-plus branch
`bench/picker-v2`, `benchmarks/peak_picking_v2/results/round2/SUMMARY.md`. Protocol fixed before any
held-out run. Verdict on every family: keep local maximum as the default.

| Files | Use | Gain of the alternative over local maximum | Fragment tolerance |
| --- | --- | --- | --- |
| Thermo Orbitrap with stored centroids | `peakPicking vendor` | stored centroids +1,620 PSMs (+1.24%, +1,266 to +1,974); Q Exactive, 6 runs | 15 and 20 ppm level |
| Thermo Orbitrap, profile only | `peakPicking gaussian` | +1,636 PSMs (+1.25%, +1,283 to +1,989); fragment MAD 4.83 to 1.33 ppm | 15 and 20 ppm level |
| SCIEX TripleTOF 6600 | local maximum (default) | `gaussian` +506 (+0.22%, +189 to +823) at 20 ppm; none at 50 ppm | 20 ppm gives local maximum +4.2% over 50 ppm |
| Waters Synapt XS | local maximum (default) | `gaussian` +0.3% to +1.5% at 15 to 50 ppm (exploratory: measured after the decision) | tune per instrument: 30 ppm best, 15 ppm -5.3% against 50 ppm |

Conversion CPU of `gaussian` against local maximum (user plus system time, one thread, 3 alternating
repeats, exclusive ajs jobs 9150-9152, not contended, not throttled; same files as the output check):
Q Exactive b1906 first 5,000 spectra 0.72 times (37.9 against 52.8 s), TripleTOF 6600 Alpha_01 first
5,000 spectra 0.58 times (15.8 against 27.2 s), Xevo G2-XS RF436 whole file (1,932 spectra) 0.97 times
(89.7 against 92.3 s). On TOF data the fragment tolerance changes PSMs more than the picker does.

**Zero-intensity samples.** Local maximum keeps the zero-intensity samples around each peak, as pwiz
does; `gaussian` writes peaks only. On 20 spectra of b1906 (index 2000-2019) both give the same 5,341
peaks, but local maximum writes 35,391 points, 30,050 of them zero. `--filter "zeroSamples removeExtra"`
after `peakPicking` removes them and keeps the same 5,341 peaks (checked on those spectra). Whole b1906
file (67,599 spectra), default mzML output (zlib): local maximum 4.25 GB, local maximum with `zeroSamples
removeExtra` 1.21 GB, `gaussian` 1.21 GB. On the Xevo file (1,932 spectra) local maximum writes 75,734,470 points, 19,640,874 of
them zero (56,093,596 nonzero), and `gaussian` 53,999,464 points, none zero; yet the `gaussian` mzML
is larger (601 against 373 MB). Both files use zlib compression, rawbridge's default, with 64-bit m/z
and 32-bit intensity arrays: before compression the `gaussian` arrays are smaller (about 648 against
909 MB), so the local maximum arrays compress better. Why they compress better was not checked.

Not tested: Agilent, Bruker BAF, Shimadzu, timsTOF profile data; ion trap MS2; Orbitrap Astral,
Exploris and other newer Orbitraps; SCIEX ZenoTOF and SCIEX instruments other than the TripleTOF 6600;
Waters instruments other than Synapt XS and Xevo G2-XS, and Waters MSe; label-free quantification on
Waters (one run per condition); DIA, metabolomics and top-down data.
