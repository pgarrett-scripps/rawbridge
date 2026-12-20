# Crate names and layout before the first publish (proposal, for Ty to pick)

Names on crates.io are permanent. Main has 34 packages (33 published): 9 `rawbridge-*` reader
crates, 23 `rawbridge-msc-*` crates, the umbrella `rawbridge` and the binary `rawbridge-cli`.
Every published crate's dependencies must be published too, so "internal" here means folded into
a published crate, not left unpublished. Nothing is renamed until Ty picks an option.

## (a) The vendor pairs: what each does

| Decoder (bytes to scans) | msconvert adapter | What the adapter adds |
| --- | --- | --- |
| `rawbridge-thermo` (13.2k lines) | `rawbridge-msc-reader-thermo` (4.0k) | pwiz `Reader_Thermo` semantics on top of the decoder: pwiz spectrum IDs, CV terms, instrument and scan metadata, msconvert options (`--simAsSpectra`, `--combineIonMobilitySpectra`), fail-closed checks |
| `rawbridge-bruker-tdf`, `-bruker-baf` (+ facade `rawbridge-bruker`, 14 lines) | `rawbridge-msc-reader-bruker`, `-reader-bruker-baf` | same, for `Reader_Bruker` |
| `rawbridge-waters`, `-sciex`, `-agilent`, `-shimadzu` (+ shared `rawbridge-core`) | `rawbridge-msc-reader-*` | same, per vendor |

The decoders depend on nothing of the msconvert layer; sage-plus uses them alone, so they stay
separate crates. The adapters depend on the pwiz data model (`msc-model`, `msc-cv`, 27k lines). Merging
an adapter into its decoder would put that model behind every decoder; behind a feature it is
possible but makes 7 crates carry 2 personalities. Users never need an adapter directly: the
umbrella `rawbridge` is the only consumer besides the CLI. So the pairs should not merge; the
adapters should disappear from the public list by folding (below).

## (b) and (c) Options

**Option 1, recommended: 14 published crates, no `msc`.** Fold by role:

| Published crate | Made of | Why |
| --- | --- | --- |
| `rawbridge` | umbrella + the 7 `msc-reader-*` adapters as private modules + `rawbridge-bruker` facade (features per vendor, as now) | users depend on this; the adapters are its plumbing |
| `rawbridge-cli` | app + `msc-cli` + `msc-convert` + `msc-report` | the msconvert driver has no other user |
| `rawbridge-msdata` | `msc-model` + `msc-io` + `msc-numcodec` | the pwiz MSData model, its reader/writer interfaces and array codecs |
| `rawbridge-cv` | `msc-cv` | 20k lines of generated term data with its own licence (CC-BY-4.0); separate keeps the SPDX clean and caches well |
| `rawbridge-formats` | `msc-mzml`, `-mgf`, `-ms12`, `-mzxml`, `-text`, `-hdf5fmt`, `-mzpeak` (one feature per format) | open-format readers and writers |
| `rawbridge-filters` | `msc-filters` | the `--filter` engine and peak pickers (33k lines; its own mixed licence) |
| `rawbridge-core`, `-thermo`, `-bruker-tdf`, `-bruker-baf`, `-waters`, `-sciex`, `-agilent`, `-shimadzu` | unchanged | standalone decoders |

`msc-diff` and `rawbridge-robustness` stay unpublished (dev-only). Cost: about 2 hours of agent
time, mostly moving files and rewriting `use msc_x::` paths; it conflicts with any open reader
branch, so it should run after the last vendor branch (SCIEX) lands. Crate-level parallel
compilation drops a little (formats and filters become larger units).

**Option 2: rename only, 33 published crates.** Drop the `msc-` infix and keep the split:
`rawbridge-mzml`, `rawbridge-mgf`, `rawbridge-filters`, `rawbridge-model`, `rawbridge-cv`, ...,
and the adapters become `rawbridge-thermo-msdata` and so on. Cargo.toml-only, about 30 minutes,
no conflicts. The pair confusion stays (two Thermo crates), and crates.io shows 33 entries.

**Option 3: Option 1 plus folding the decoders.** One `rawbridge` crate holding everything except
`rawbridge-cli`. Fewest names (2), but sage-plus and anyone wanting one vendor would compile the
whole msconvert layer, and the decoders' separate licences/histories (IMPORT.md) blur.

## Recommendation

Option 1. Users see one obvious entry point (`rawbridge`), the eight decoders are clearly "one
per vendor", and the four support crates have names that say what they are. The publish
script's rate limit then costs 14 new crates: 5 at once, then 9 at one per 10 minutes, about 1.5
hours instead of 4 h 40 min.
