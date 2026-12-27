// Reimplemented from black-box study of LabSolutions .lcd data files compared with the oracle's
// output (pwiz msconvert 3.0.26121, ed8dc8a, vendor reader). No Shimadzu SDK, DLL or vendor code
// was used, and no code was copied. Taken from ProteoWizard
// pwiz/data/vendor_readers/Shimadzu/ShimadzuRawData.cs (pwiz master as of 2026-12-20,
// Apache-2.0, see NOTICE): two constants and how they are applied, MASS_MULTIPLIER
// (1/10000, multiplied) and TIME_MULTIPLIER (0.001, multiplied), and three facts: collision
// energy is reported as its absolute value, chromatogram intensities are integers, and the TIC is a per-time sum. The byte layout was derived from the data alone.
// Every rule below is recorded with the file it was observed on in docs/differences.md; anything
// not observed there fails closed with Error::Unsupported.

//! Triple-quadrupole SRM (MRM) data (LCMS-8050, LCMS-8060) in the `TLM Raw Data` storage.
//!
//! Observed on the pwiz fixture `20140312_六mix_column_1 (scheduled) 一个试.lcd` (LCMS-8050,
//! 143 transitions) and PRIDE PXD041820 `6.lcd`, PXD080316 `Jurkat-cont.lcd` and PXD080393
//! `PRT_G495F-1F22.lcd` (LCMS-8060; 113, 336 and 1887 transitions), against pwiz msconvert
//! 3.0.26121. Q1, Q3, collision energy, channel, event, every time and every smoothed intensity
//! match. Segment numbers are this reader's own.

use crate::Result;
use crate::lcd::{
    Polarity, malformed, parse_analysis_date, parse_system_name, read_stream, u16_at, u32_at,
    u64_at, unsupported,
};
use crate::smooth::{SETTINGS_STREAM, Smoothing};
use std::collections::BTreeMap;
use std::path::Path;

/// `TLM Raw Data/Mass Parameters` starts with this name.
const MASS_PARAMETERS_MAGIC: &[u8] = b"CTLM3030Parameters\0";
/// Method storage present in every verified file (the pwiz fixture and the three LCMS-8060 runs).
const METHOD_STORAGE: &str = "/GUMM_Information/ShimadzuLCMS3030.1";
/// Record versions of the parameter records seen: 7 (MTBLS2376, MTBLS14423), 9 (2014 fixture) and
/// 11 (2018-2026 files).
const RECORD_VERSIONS: [u16; 3] = [7, 9, 11];
/// Sizes of an event record and of a channel record in the parameters.
const EVENT_RECORD: u32 = 0x9C;
const CHANNEL_RECORD: u32 = 0x6E;
/// Offset of the collision energy (i32, 1e-3 V, negative) in a channel record, from its size
/// field.
const CHANNEL_CE: usize = 98;
/// Offset of Q1 and Q3 (u32, 1e-4 m/z) in a channel record, from its size field.
const CHANNEL_Q: usize = 6;
/// Size of the `Spectrum Index` record: block size, event, block offset (u64), two counters.
const INDEX_RECORD: usize = 24;
/// Header of a decompressed data block, then one (Q1, Q3, intensity) u32 triple per channel.
const BLOCK_HEADER: usize = 44;
const BLOCK_CHANNEL: usize = 12;
/// The top bit of a stored intensity is a flag, not part of the count: set in MTBLS16604 on three
/// points of 20,000,000, where msconvert's values follow from 20,000,000 (probably the detector's
/// limit).
const INTENSITY: u32 = u32::MAX >> 1;
/// Offset of the block header's scan mode (u16) and its values on the verified files, all
/// positive: 0xCD18 on the pwiz fixture, 0x0D18 on the three LCMS-8060 runs. By analogy with the
/// single-quadrupole scan mode, bit 2 probably marks negative scans; that was not observed, and
/// any other value is refused.
const BLOCK_MODE: usize = 0x20;
const POSITIVE_MODES: [u16; 2] = [0x0D18, 0xCD18];
/// Block m/z unit (1e-2 m/z) in SDK mass units (1e-4 m/z), and pwiz `MassMultiplier`.
const BLOCK_MZ_UNITS: u64 = 100;
const MASS_MULTIPLIER: f64 = 1.0 / 10_000.0;
/// pwiz `TimeMultiplier`: raw times are milliseconds.
const TIME_MULTIPLIER: f64 = 0.001;
/// Method Q1/Q3 can be more precise than the block value pwiz reports (393.2658 vs 393.25);
/// the two must agree within this many 1e-4 m/z units.
const Q_TOLERANCE: u64 = 500;

/// One SRM transition (pwiz `SRMTransition`).
#[derive(Clone, Debug, PartialEq)]
pub struct SrmTransition {
    /// Precursor m/z.
    pub q1: f64,
    /// Product m/z.
    pub q3: f64,
    /// 1-based channel within the event.
    pub channel: u32,
    /// Event number.
    pub event: u32,
    /// Segment number: this reader's own (events acquired over the same cycles, ordered by
    /// first time, then last time descending, then event); pwiz's SDK numbers them
    /// differently on some files.
    pub segment: u32,
    /// Collision energy (V, absolute value).
    pub collision_energy: f64,
    /// Polarity (only positive was observed).
    pub polarity: Polarity,
}

/// An open triple-quadrupole SRM .lcd file.
pub struct SrmFile {
    system_name: String,
    notes: Vec<String>,
    analysis_date: Option<i64>,
    transitions: Vec<SrmTransition>,
    /// Per transition: (times in seconds, stored intensities).
    chromatograms: Vec<(Vec<f64>, Vec<f64>)>,
    tic: (Vec<f64>, Vec<f64>),
    /// The same intensities, smoothed as the SDK does.
    smoothed: Vec<Vec<f64>>,
    smoothed_tic: Vec<f64>,
}

/// Channel records of the method's events: event -> [(Q1, Q3, CE)] in 1e-4 m/z and 1e-3 V.
type Method = BTreeMap<u32, Vec<(u32, u32, i32)>>;
/// An event's first and last block: ((ms, cycle), (ms, cycle)).
type Span = ((u32, u32), (u32, u32));

fn parse_mass_parameters(b: &[u8]) -> Result<Method> {
    if !b.starts_with(MASS_PARAMETERS_MAGIC) {
        return Err(unsupported(
            "TLM Raw Data/Mass Parameters is not the verified CTLM3030Parameters layout",
        ));
    }
    // records are "<u32 size><u16 version>..."; event records (size 0x9C) are followed by
    // their channel records (size 0x6E)
    let mut events: Method = BTreeMap::new();
    let mut current: Option<u32> = None;
    let mut i = 64;
    while i + 6 <= b.len() {
        let size = u32_at(b, i);
        let version = u16_at(b, i + 4);
        if !RECORD_VERSIONS.contains(&version) || !(size == EVENT_RECORD || size == CHANNEL_RECORD)
        {
            i += 1;
            continue;
        }
        if size == EVENT_RECORD {
            if i + 8 > b.len() {
                break;
            }
            let event = u32::from(u16_at(b, i + 6));
            if events.insert(event, Vec::new()).is_some() {
                return Err(malformed(format!(
                    "TLM Raw Data/Mass Parameters defines event {event} twice"
                )));
            }
            current = Some(event);
            i += 8;
        } else {
            if i + CHANNEL_CE + 4 > b.len() {
                break;
            }
            let event = current.ok_or_else(|| {
                malformed("TLM Raw Data/Mass Parameters has a channel record before any event")
            })?;
            let q1 = u32_at(b, i + CHANNEL_Q);
            let q3 = u32_at(b, i + CHANNEL_Q + 4);
            let ce = u32_at(b, i + CHANNEL_CE) as i32;
            events.entry(event).or_default().push((q1, q3, ce));
            i += CHANNEL_CE + 4;
        }
    }
    if events.is_empty() {
        return Err(unsupported("no SRM event in TLM Raw Data/Mass Parameters"));
    }
    Ok(events)
}

/// Most channels one block may hold. The verified files have at most a few hundred per event;
/// this bounds the decompressed size a crafted header can ask for.
const MAX_BLOCK_CHANNELS: usize = 65_536;

/// Inflates one block to at most `limit` bytes, the size its header claims, itself bounded
/// by [`MAX_BLOCK_CHANNELS`], so a crafted block cannot expand without bound.
fn inflate(b: &[u8], limit: usize, what: &str) -> Result<Vec<u8>> {
    if limit > BLOCK_HEADER + MAX_BLOCK_CHANNELS * BLOCK_CHANNEL {
        return Err(malformed(format!(
            "{what}: claims {limit} decompressed bytes, over the {MAX_BLOCK_CHANNELS}-channel limit"
        )));
    }
    miniz_oxide::inflate::decompress_to_vec_zlib_with_limit(b, limit).map_err(|e| {
        malformed(format!(
            "{what}: zlib data does not decompress to its claimed size ({e:?})"
        ))
    })
}

/// Refuses a block whose scan mode is not one of the verified positive-polarity values.
fn check_block_mode(mode: u16, what: &str) -> Result<()> {
    if POSITIVE_MODES.contains(&mode) {
        return Ok(());
    }
    Err(unsupported(format!(
        "{what}: block mode {mode:#06x} was not observed (verified: 0x0d18, 0xcd18, both positive; negative-polarity SRM is not supported)"
    )))
}

/// One channel's points while reading: (block Q1, block Q3, [(ms, intensity)]).
type Series = (u32, u32, Vec<(u32, u32)>);

impl SrmFile {
    /// Opens a triple-quadrupole `.lcd` (storage `TLM Raw Data`) and decodes every block.
    pub fn open(path: &Path) -> Result<Self> {
        let mut c =
            cfb::open(path).map_err(|e| malformed(format!("not an OLE2 compound file ({e})")))?;
        if !c.is_stream("/TLM Raw Data/MS Raw Data") {
            return Err(unsupported(
                "no TLM Raw Data/MS Raw Data stream (not triple-quadrupole data)",
            ));
        }
        // every verified file (LCMS-8050 and LCMS-8060) has the LCMS-3030 family's method
        // storage; another family's TLM layout was not checked against an oracle
        let mut notes = Vec::new();
        if !c.is_storage(METHOD_STORAGE) {
            notes.push(format!(
                "no {METHOD_STORAGE}: not an LCMS-8050 or 8060, the models compared with msconvert"
            ));
        }
        let method = parse_mass_parameters(&read_stream(&mut c, "/TLM Raw Data/Mass Parameters")?)?;
        let idx = read_stream(&mut c, "/TLM Raw Data/Spectrum Index")?;
        let raw = read_stream(&mut c, "/TLM Raw Data/MS Raw Data")?;
        if idx.is_empty() || !idx.len().is_multiple_of(INDEX_RECORD) {
            return Err(malformed(format!(
                "TLM Raw Data/Spectrum Index size {} is not a multiple of {INDEX_RECORD}",
                idx.len()
            )));
        }

        // event -> channels, and the cycles each event was acquired in
        let mut series: BTreeMap<u32, Vec<Series>> = BTreeMap::new();
        let mut span: BTreeMap<u32, Span> = BTreeMap::new();
        let mut tic: (Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new());
        // per event: its blocks' positions in the TIC and times (ms)
        let mut event_blocks: BTreeMap<u32, Vec<(usize, u32)>> = BTreeMap::new();
        for k in 0..idx.len() / INDEX_RECORD {
            let r = &idx[k * INDEX_RECORD..];
            let size = u32_at(r, 0) as usize;
            let event = u32_at(r, 4);
            let offset = usize::try_from(u64_at(r, 8)).unwrap_or(usize::MAX);
            let what = format!("TLM block {}", k + 1);
            if offset.checked_add(size).is_none_or(|end| end > raw.len()) || size < 12 {
                return Err(malformed(format!("{what}: past the end of MS Raw Data")));
            }
            let blk = &raw[offset..offset + size];
            let (marker, ulen, clen) = (u32_at(blk, 0), u32_at(blk, 4) as usize, u32_at(blk, 8));
            if marker != u32::MAX || clen as usize + 12 != size {
                return Err(malformed(format!("{what}: not a verified block header")));
            }
            let d = inflate(&blk[12..], ulen, &what)?;
            if d.len() != ulen
                || d.len() < BLOCK_HEADER
                || !(d.len() - BLOCK_HEADER).is_multiple_of(BLOCK_CHANNEL)
            {
                return Err(malformed(format!(
                    "{what}: decompressed size {} is wrong",
                    d.len()
                )));
            }
            let t = u32_at(&d, 0);
            let cycle = u32_at(&d, 12);
            if u32_at(&d, 8) != event {
                return Err(malformed(format!("{what}: event differs from the index")));
            }
            check_block_mode(u16_at(&d, BLOCK_MODE), &what)?;
            let channels = method.get(&event).ok_or_else(|| {
                unsupported(format!("{what}: event {event} is not in Mass Parameters"))
            })?;
            let n = (d.len() - BLOCK_HEADER) / BLOCK_CHANNEL;
            if n != channels.len() {
                return Err(unsupported(format!(
                    "{what}: {n} channels, Mass Parameters lists {} for event {event}",
                    channels.len()
                )));
            }
            let ser = series
                .entry(event)
                .or_insert_with(|| vec![(0, 0, Vec::new()); n]);
            let mut sum = 0u64;
            for (ch, s) in ser.iter_mut().enumerate() {
                let o = BLOCK_HEADER + ch * BLOCK_CHANNEL;
                let (q1, q3, y) = (
                    u32_at(&d, o),
                    u32_at(&d, o + 4),
                    u32_at(&d, o + 8) & INTENSITY,
                );
                if s.2.is_empty() {
                    let (mq1, mq3, _) = channels[ch];
                    let near = |block: u32, m: u32| {
                        (u64::from(block) * BLOCK_MZ_UNITS).abs_diff(u64::from(m)) <= Q_TOLERANCE
                    };
                    if !near(q1, mq1) || !near(q3, mq3) {
                        return Err(unsupported(format!(
                            "{what}: event {event} channel {} Q1/Q3 differ from Mass Parameters",
                            ch + 1
                        )));
                    }
                    (s.0, s.1) = (q1, q3);
                } else if (q1, q3) != (s.0, s.1) {
                    return Err(malformed(format!(
                        "{what}: event {event} channel {} changes Q1/Q3",
                        ch + 1
                    )));
                }
                if let Some(&(last, _)) = s.2.last()
                    && t <= last
                {
                    return Err(malformed(format!("{what}: time {t} ms is not increasing")));
                }
                s.2.push((t, y));
                sum += u64::from(y);
            }
            span.entry(event)
                .and_modify(|sp| sp.1 = (t, cycle))
                .or_insert(((t, cycle), (t, cycle)));
            event_blocks.entry(event).or_default().push((k, t));
            tic.0.push(f64::from(t) * TIME_MULTIPLIER);
            tic.1.push(sum as f64);
        }
        // a run stopped before a scheduled window opened
        let never: Vec<String> = method
            .iter()
            .filter(|(e, _)| !series.contains_key(e))
            .map(|(e, channels)| format!("{e} ({} transitions)", channels.len()))
            .collect();
        if !never.is_empty() {
            notes.push(format!(
                "SRM events left out, no data was acquired for them: {}",
                never.join(", ")
            ));
        }

        // the SDK's smoothing: each transition, and each event's sum for the TIC
        let settings = c
            .is_stream(SETTINGS_STREAM)
            .then(|| read_stream(&mut c, SETTINGS_STREAM))
            .transpose()?;
        let smoothing = Smoothing::parse(settings.as_deref())?;
        let mut work = 0;
        let mut smoothed_tic = vec![0.0; tic.0.len()];
        for blocks in event_blocks.values() {
            let t: Vec<u32> = blocks.iter().map(|&(_, t)| t).collect();
            let y: Vec<f64> = blocks.iter().map(|&(k, _)| tic.1[k]).collect();
            for (&(k, _), y) in blocks.iter().zip(smoothing.apply(&t, &y, &mut work)?) {
                smoothed_tic[k] = y;
            }
        }

        // segments: events with the same first and last cycle
        let mut groups: BTreeMap<(u32, u32), Vec<u32>> = BTreeMap::new();
        for (&e, &((_, c0), (_, c1))) in &span {
            groups.entry((c0, c1)).or_default().push(e);
        }
        let mut segs: Vec<Vec<u32>> = groups.into_values().collect();
        segs.sort_by_key(|es| {
            let ((t0, _), (t1, _)) = span[&es[0]];
            (t0, std::cmp::Reverse(t1), es[0])
        });

        let mut transitions = Vec::new();
        let mut chromatograms = Vec::new();
        let mut smoothed = Vec::new();
        for (si, es) in segs.iter().enumerate() {
            for &e in es {
                for (ch, (q1, q3, pts)) in series[&e].iter().enumerate() {
                    let ce = method[&e][ch].2;
                    transitions.push(SrmTransition {
                        q1: (u64::from(*q1) * BLOCK_MZ_UNITS) as f64 * MASS_MULTIPLIER,
                        q3: (u64::from(*q3) * BLOCK_MZ_UNITS) as f64 * MASS_MULTIPLIER,
                        channel: ch as u32 + 1,
                        event: e,
                        segment: si as u32 + 1,
                        collision_energy: f64::from(ce.unsigned_abs()) / 1000.0,
                        polarity: Polarity::Positive,
                    });
                    let ms: Vec<u32> = pts.iter().map(|&(t, _)| t).collect();
                    let stored: Vec<f64> = pts.iter().map(|&(_, y)| f64::from(y)).collect();
                    smoothed.push(smoothing.apply(&ms, &stored, &mut work)?);
                    let seconds = ms.iter().map(|&t| f64::from(t) * TIME_MULTIPLIER);
                    chromatograms.push((seconds.collect(), stored));
                }
            }
        }

        let system_name = if c.exists("/GUMM_Information/GUMMSubStg/SystemInformation") {
            parse_system_name(&read_stream(
                &mut c,
                "/GUMM_Information/GUMMSubStg/SystemInformation",
            )?)
        } else {
            None
        }
        // empty is an unknown instrument, like a name without a known model
        .unwrap_or_default();
        let analysis_date = if c.exists("/File Property") {
            parse_analysis_date(&read_stream(&mut c, "/File Property")?)
        } else {
            None
        };
        Ok(SrmFile {
            notes,
            system_name,
            analysis_date,
            transitions,
            chromatograms,
            tic,
            smoothed,
            smoothed_tic,
        })
    }

    /// What was left out or not compared with msconvert.
    pub fn notes(&self) -> &[String] {
        &self.notes
    }

    /// pwiz `getSystemName`; empty when the file has none.
    pub fn system_name(&self) -> &str {
        &self.system_name
    }

    /// pwiz `getAnalysisDate`: wall-clock seconds since the Unix epoch.
    pub fn analysis_date(&self) -> Option<i64> {
        self.analysis_date
    }

    /// pwiz `getTransitions`, in segment, event, channel order.
    pub fn transitions(&self) -> &[SrmTransition] {
        &self.transitions
    }

    /// The stored points of transition `i` (index into [`Self::transitions`]): times in
    /// seconds, intensities in counts.
    pub fn chromatogram(&self, i: usize) -> Option<(&[f64], &[f64])> {
        self.chromatograms
            .get(i)
            .map(|(t, y)| (t.as_slice(), y.as_slice()))
    }

    /// TIC: the sum of each block's stored intensities, at the block's time (seconds).
    pub fn tic(&self) -> (&[f64], &[f64]) {
        (&self.tic.0, &self.tic.1)
    }

    /// [`Self::chromatogram`] with the intensities smoothed by the file's settings, as
    /// Shimadzu's SDK and so msconvert return them.
    pub fn smoothed_chromatogram(&self, i: usize) -> Option<(&[f64], &[f64])> {
        let (t, _) = self.chromatograms.get(i)?;
        Some((t, self.smoothed.get(i)?))
    }

    /// [`Self::tic`] as Shimadzu's SDK and so msconvert return it: each event's sums smoothed
    /// by the file's settings.
    pub fn smoothed_tic(&self) -> (&[f64], &[f64]) {
        (&self.tic.0, &self.smoothed_tic)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// zlib of 4096 zero bytes (26 bytes compressed).
    const ZEROS_4096: [u8; 26] = [
        0x78, 0xda, 0xed, 0xc1, 0x01, 0x0d, 0x00, 0x00, 0x00, 0xc2, 0xa0, 0xf7, 0x4f, 0x6d, 0x0f,
        0x07, 0x14, 0x00, 0x00, 0x00, 0xf0, 0x6e, 0x10, 0x00, 0x00, 0x01,
    ];

    #[test]
    fn inflate_stops_at_the_claimed_size() {
        assert_eq!(inflate(&ZEROS_4096, 4096, "t").unwrap().len(), 4096);
        // a header claiming less than the data expands to is refused, not inflated in full
        assert!(inflate(&ZEROS_4096, 100, "t").is_err());
    }

    #[test]
    fn only_the_verified_block_modes_are_read() {
        for mode in POSITIVE_MODES {
            check_block_mode(mode, "t").unwrap();
        }
        // bit 2 (negative by analogy), and values without it that were never seen
        for mode in [0x0D1C, 0x0D19, 0x0000, 0xA041] {
            assert!(check_block_mode(mode, "t").is_err(), "{mode:#06x}");
        }
    }

    #[test]
    fn inflate_refuses_a_huge_claim() {
        assert!(inflate(&ZEROS_4096, u32::MAX as usize, "t").is_err());
    }
}
