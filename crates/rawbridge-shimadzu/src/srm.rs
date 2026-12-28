// Reimplemented from black-box study of LabSolutions .lcd data files compared with the oracle's
// output (pwiz msconvert 3.0.26121, ed8dc8a, vendor reader). No Shimadzu SDK, DLL or vendor code
// was used, and no code was copied. Taken from ProteoWizard
// pwiz/data/vendor_readers/Shimadzu/ShimadzuRawData.cs (pwiz master as of 2026-12-20,
// Apache-2.0, see NOTICE): two constants and how they are applied, MASS_MULTIPLIER
// (1/10000, multiplied) and TIME_MULTIPLIER (0.001, multiplied), and three facts: collision
// energy is reported as its absolute value, chromatogram intensities are integers, and the TIC is a per-time sum. The byte layout was derived from the data alone.
// Every rule below is recorded with the file it was observed on in docs/differences.md; anything
// not observed there fails closed with Error::Unsupported.

//! Triple-quadrupole SRM (MRM) data (LCMS-8040, LCMS-8050, LCMS-8060) in the `TLM Raw Data` storage.
//!
//! Compared with pwiz msconvert 3.0.26121 on the pwiz fixture `20140312_六mix_column_1 (scheduled)
//! 一个试.lcd` (LCMS-8050) and 15 public files: Q1, Q3, collision energy, channel, event, segment,
//! polarity, every time and every smoothed intensity match.

use crate::Result;
use crate::lcd::{
    Polarity, malformed, parse_analysis_date, parse_system_name, read_stream, u16_at, u32_at,
    u64_at, unsupported,
};
use crate::smooth::{SETTINGS_STREAM, Smoothing};
use rawbridge_core::{AcquisitionType, RunInfo};
use std::collections::BTreeMap;
use std::path::Path;

/// `TLM Raw Data/Mass Parameters`, or in older files the method's mass parameters, start with
/// this name.
const MASS_PARAMETERS_MAGIC: &[u8] = b"CTLM3030Parameters\0";
/// Method storage present in every verified file (the pwiz fixture and the three LCMS-8060 runs).
const METHOD_STORAGE: &str = "/GUMM_Information/ShimadzuLCMS3030.1";
/// The method in it, which holds the mass parameters of older files.
const METHOD_STREAM: &str = "/GUMM_Information/ShimadzuLCMS3030.1/GUM.METHOD";
/// Record versions of the parameter records compared with msconvert. Another version is read with
/// a note: the block data confirm Q1, Q3, the channel count and the polarity.
const RECORD_VERSIONS: [u16; 4] = [7, 9, 11, 22];
/// Offset of the first event record in the parameters.
const FIRST_EVENT: usize = 260;
/// Offsets in an event record, from its size field, of the acquisition window (two u32, ms) and
/// the scan mode (u16), and the mode of SRM events.
const EVENT_WINDOW: usize = 144;
const EVENT_MODE: usize = 148;
/// Offset of the polarity (u16, 1 negative) and, of scan events, the ranges of Q1 and Q3 (two u32
/// each, 1e-4 m/z).
const EVENT_POLARITY: usize = 150;
const EVENT_RANGES: usize = 242;
pub(crate) const SRM_MODE: u16 = 0x0F;
/// Sizes of an event record and of a channel record in the parameters.
const EVENT_RECORD: u32 = 0x9C;
const CHANNEL_RECORD: u32 = 0x6E;
/// Offset of the collision energy (i32, 1e-3 V, negative for positive ions and positive for
/// negative ions) in a channel record, from its size field.
const CHANNEL_CE: usize = 98;
/// Offset of Q1 and Q3 (u32, 1e-4 m/z) in a channel record, from its size field.
const CHANNEL_Q: usize = 6;
/// Size of the `Spectrum Index` record: block size, event, block offset (u64), two counters.
pub(crate) const INDEX_RECORD: usize = 24;
/// Header of a decompressed data block, then one (Q1, Q3, intensity) u32 triple per channel.
pub(crate) const BLOCK_HEADER: usize = 44;
pub(crate) const BLOCK_CHANNEL: usize = 12;
/// The top bit of a stored intensity is a flag, not part of the count: set in MTBLS16604 on three
/// points of 20,000,000, where msconvert's values follow from 20,000,000 (probably the detector's
/// limit).
pub(crate) const INTENSITY: u32 = u32::MAX >> 1;
/// The blocks of older files (LCMS-8040, MSV000079642) are not compressed: a longer header, which
/// ends with the size of the channel data and the channel count, and 20 bytes per channel, the
/// intensity in the last four.
const OLD_BLOCK_HEADER: usize = 296;
const OLD_BLOCK_CHANNEL: usize = 20;
/// Offset of the scan mode (u16) in both headers. Seen: 0x0D18 to 0x0D1B, 0xCD18 to 0xCD1B, 0xDD1A
/// and 0xDD1B. Bit 0 marks negative polarity (1,074 transitions in 12 files); bit 1 changes from
/// block to block and changes nothing in msconvert's output.
pub(crate) const BLOCK_MODE: usize = 0x20;
const OLD_BLOCK_MODE: usize = 0x2C;
/// Block m/z unit (1e-2 m/z) in SDK mass units (1e-4 m/z), and pwiz `MassMultiplier`.
pub(crate) const BLOCK_MZ_UNITS: u64 = 100;
pub(crate) const MASS_MULTIPLIER: f64 = 1.0 / 10_000.0;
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
    /// Segment number, as pwiz's SDK gives it: events with the same acquisition window in the
    /// method are one segment, numbered by the start of the window.
    pub segment: u32,
    /// Collision energy (V, absolute value).
    pub collision_energy: f64,
    /// Polarity.
    pub polarity: Polarity,
}

/// An open triple-quadrupole SRM .lcd file.
pub struct SrmFile {
    system_name: String,
    warnings: Vec<String>,
    analysis_date: Option<i64>,
    transitions: Vec<SrmTransition>,
    /// Per transition: (times in seconds, stored intensities).
    chromatograms: Vec<(Vec<f64>, Vec<f64>)>,
    tic: (Vec<f64>, Vec<f64>),
    /// The same intensities, smoothed as the SDK does.
    smoothed: Vec<Vec<f64>>,
    smoothed_tic: Vec<f64>,
}

/// An event of the method.
#[derive(Debug, Default)]
pub(crate) struct Event {
    /// Start and end of the acquisition (ms).
    pub(crate) window: (u32, u32),
    /// (Q1, Q3, CE) in 1e-4 m/z and 1e-3 V.
    pub(crate) channels: Vec<(u32, u32, i32)>,
    pub(crate) mode: u16,
    pub(crate) polarity: u16,
    /// Ranges of a scan event (1e-4 m/z); 0 when the record ends before them.
    pub(crate) q1: (u32, u32),
    pub(crate) q3: (u32, u32),
}
pub(crate) type Method = BTreeMap<u32, Event>;

pub(crate) fn parse_mass_parameters(b: &[u8], warnings: &mut Vec<String>) -> Result<Method> {
    if !b.starts_with(MASS_PARAMETERS_MAGIC) || b.len() < FIRST_EVENT + EVENT_POLARITY + 2 {
        return Err(unsupported(
            "the mass parameters are not the verified CTLM3030Parameters layout",
        ));
    }
    if u32_at(b, FIRST_EVENT) != EVENT_RECORD {
        return Err(unsupported(
            "no event record at the start of the mass parameters",
        ));
    }
    let version = u16_at(b, FIRST_EVENT + 4);
    if !RECORD_VERSIONS.contains(&version) {
        warnings.push(format!(
            "mass parameters of version {version}: not compared with msconvert"
        ));
    }
    // records are "<u32 size><u16 version>..."; event records (size 0x9C) are followed by
    // their channel records (size 0x6E)
    let mut events: Method = BTreeMap::new();
    let mut current: Option<u32> = None;
    let mut i = FIRST_EVENT;
    while i + 6 <= b.len() {
        let size = u32_at(b, i);
        if u16_at(b, i + 4) != version || !(size == EVENT_RECORD || size == CHANNEL_RECORD) {
            i += 1;
            continue;
        }
        if size == EVENT_RECORD {
            if i + EVENT_POLARITY + 2 > b.len() {
                break;
            }
            let event = u32::from(u16_at(b, i + 6));
            let mode = u16_at(b, i + EVENT_MODE);
            let window = (u32_at(b, i + EVENT_WINDOW - 4), u32_at(b, i + EVENT_WINDOW));
            let field = |at: usize| {
                b.get(i + EVENT_RANGES + at..i + EVENT_RANGES + at + 4)
                    .map_or(0, |v| u32_at(v, 0))
            };
            let record = Event {
                window,
                channels: Vec::new(),
                mode,
                polarity: u16_at(b, i + EVENT_POLARITY),
                q1: (field(0), field(4)),
                q3: (field(8), field(12)),
            };
            if events.insert(event, record).is_some() {
                return Err(malformed(format!(
                    "the mass parameters define event {event} twice"
                )));
            }
            current = Some(event);
            i += 8;
        } else {
            if i + CHANNEL_CE + 4 > b.len() {
                break;
            }
            let event = current.and_then(|e| events.get_mut(&e)).ok_or_else(|| {
                malformed("the mass parameters have a channel record before any event")
            })?;
            let q1 = u32_at(b, i + CHANNEL_Q);
            let q3 = u32_at(b, i + CHANNEL_Q + 4);
            let ce = u32_at(b, i + CHANNEL_CE) as i32;
            event.channels.push((q1, q3, ce));
            i += CHANNEL_CE + 4;
        }
    }
    Ok(events)
}

/// The mass parameters of the raw data, or in older files of the method.
pub(crate) fn mass_parameters(c: &mut cfb::CompoundFile<std::fs::File>) -> Result<Vec<u8>> {
    if c.is_stream("/TLM Raw Data/Mass Parameters") {
        read_stream(c, "/TLM Raw Data/Mass Parameters")
    } else if c.is_stream(METHOD_STREAM) {
        method_mass_parameters(&read_stream(c, METHOD_STREAM)?)
    } else {
        Err(unsupported(
            "no mass parameters, in the raw data or the method",
        ))
    }
}

/// Whether some event of the method is a scan and not SRM. False when the method cannot be read:
/// opening the file then says why.
pub(crate) fn has_scans(c: &mut cfb::CompoundFile<std::fs::File>) -> bool {
    mass_parameters(c)
        .and_then(|b| parse_mass_parameters(&b, &mut Vec::new()))
        .is_ok_and(|method| method.values().any(|e| e.mode != SRM_MODE))
}

/// Whether Q1 or Q3 of a block (1e-2 m/z) is the method's (1e-4 m/z).
pub(crate) fn q_agrees(block: u32, method: u32) -> bool {
    (u64::from(block) * BLOCK_MZ_UNITS).abs_diff(u64::from(method)) <= Q_TOLERANCE
}

/// The mass parameters in the method (UTF-16 XML), as hexadecimal digits.
fn method_mass_parameters(method: &[u8]) -> Result<Vec<u8>> {
    let units: Vec<u16> = method
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .collect();
    let text = String::from_utf16_lossy(&units);
    let bad = || malformed("GUM.METHOD has no readable <UPD ID=\"Mass\"> mass parameters");
    let (_, value) = text.split_once("<UPD ID=\"Mass\"><Val>").ok_or_else(bad)?;
    let (value, _) = value.split_once("</Val>").ok_or_else(bad)?;
    // "<size>\t<count>\t<digits>"
    let mut fields = value.split('\t');
    let size: usize = fields
        .next()
        .and_then(|f| f.trim().parse().ok())
        .ok_or_else(bad)?;
    let digits = fields.nth(1).ok_or_else(bad)?.trim().as_bytes();
    if size.checked_mul(2) != Some(digits.len()) {
        return Err(bad());
    }
    digits
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            let digit = |c: u8| char::from(c).to_digit(16);
            Some((digit(pair[0])? * 16 + digit(pair[1])?) as u8)
        })
        .collect::<Option<_>>()
        .ok_or_else(bad)
}

/// Sorts as pwiz's SDK does (.NET's quicksort before version 4.5), which decides the order of
/// equal keys. The recursion takes the shorter part.
fn sort_as_sdk<T: Copy>(a: &mut [T], key: impl Fn(&T) -> u32 + Copy) {
    let mut a = a;
    while a.len() > 1 {
        let (mut i, mut j) = (0, a.len() - 1);
        let mid = j / 2;
        for (x, y) in [(0, mid), (0, j), (mid, j)] {
            if key(&a[x]) > key(&a[y]) {
                a.swap(x, y);
            }
        }
        let pivot = key(&a[mid]);
        // i may pass the end and j the start by one: count j from 1
        j += 1;
        loop {
            while key(&a[i]) < pivot {
                i += 1;
            }
            while pivot < key(&a[j - 1]) {
                j -= 1;
            }
            if i + 1 > j {
                break;
            }
            a.swap(i, j - 1);
            i += 1;
            j -= 1;
            if i + 1 > j {
                break;
            }
        }
        // left part ..j, right part i..
        if j <= a.len() - i {
            let (left, _) = a.split_at_mut(j);
            sort_as_sdk(left, key);
            a = &mut a[i..];
        } else {
            let (rest, right) = a.split_at_mut(i);
            sort_as_sdk(right, key);
            a = &mut rest[..j];
        }
    }
}

/// The segments' windows in order: sorted by end, then by start.
fn segments(method: &Method) -> Vec<(u32, u32)> {
    let mut windows: Vec<(u32, u32)> = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    for event in method.values() {
        if seen.insert(event.window) {
            windows.push(event.window);
        }
    }
    sort_as_sdk(&mut windows, |w| w.1);
    sort_as_sdk(&mut windows, |w| w.0);
    windows
}

/// Most channels one block may hold. The verified files have at most a few hundred per event;
/// this bounds the decompressed size a crafted header can ask for.
const MAX_BLOCK_CHANNELS: usize = 65_536;

/// Inflates one block to at most `limit` bytes, the size its header claims, itself bounded
/// by [`MAX_BLOCK_CHANNELS`], so a crafted block cannot expand without bound.
pub(crate) fn inflate(b: &[u8], limit: usize, what: &str) -> Result<Vec<u8>> {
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

/// The polarity of a block, from its scan mode; refuses modes unlike the verified ones.
pub(crate) fn block_polarity(mode: u16, what: &str) -> Result<Polarity> {
    if mode & 0x0FFC != 0x0D18 {
        return Err(unsupported(format!(
            "{what}: block mode {mode:#06x} was not observed (verified: 0x0d18 to 0x0d1b, with any highest digit)"
        )));
    }
    Ok(if mode & 1 == 0 {
        Polarity::Positive
    } else {
        Polarity::Negative
    })
}

/// A decompressed data block.
struct Block {
    time: u32,
    event: u32,
    mode: u16,
    /// (Q1, Q3, intensity).
    channels: Vec<(u32, u32, u32)>,
}

fn parse_block(b: &[u8], what: &str) -> Result<Block> {
    if b.len() < 12 {
        return Err(malformed(format!("{what}: {} bytes", b.len())));
    }
    if u32_at(b, 0) == u32::MAX {
        let (ulen, clen) = (u32_at(b, 4) as usize, u32_at(b, 8) as usize);
        if clen != b.len() - 12 {
            return Err(malformed(format!("{what}: not a verified block header")));
        }
        let d = inflate(&b[12..], ulen, what)?;
        if d.len() != ulen
            || d.len() < BLOCK_HEADER
            || !(d.len() - BLOCK_HEADER).is_multiple_of(BLOCK_CHANNEL)
        {
            return Err(malformed(format!(
                "{what}: decompressed size {} is wrong",
                d.len()
            )));
        }
        return Ok(Block {
            time: u32_at(&d, 0),
            event: u32_at(&d, 8),
            mode: u16_at(&d, BLOCK_MODE),
            channels: d[BLOCK_HEADER..]
                .as_chunks::<BLOCK_CHANNEL>()
                .0
                .iter()
                .map(|c| (u32_at(c, 0), u32_at(c, 4), u32_at(c, 8)))
                .collect(),
        });
    }
    let data = b.len().checked_sub(OLD_BLOCK_HEADER);
    if data.is_none_or(|n| {
        !n.is_multiple_of(OLD_BLOCK_CHANNEL)
            || u32_at(b, OLD_BLOCK_HEADER - 8) as usize != n
            || u32_at(b, OLD_BLOCK_HEADER - 4) as usize != n / OLD_BLOCK_CHANNEL
    }) {
        return Err(malformed(format!("{what}: not a verified block header")));
    }
    Ok(Block {
        time: u32_at(b, 0),
        event: u32_at(b, 12),
        mode: u16_at(b, OLD_BLOCK_MODE),
        channels: b[OLD_BLOCK_HEADER..]
            .as_chunks::<OLD_BLOCK_CHANNEL>()
            .0
            .iter()
            .map(|c| (u32_at(c, 0), u32_at(c, 4), u32_at(c, 16)))
            .collect(),
    })
}

/// One channel's points while reading: (block Q1, block Q3, [(ms, intensity)]).
type Series = (u32, u32, Vec<(u32, u32)>);

/// Intensities per (event, channel index).
type Smoothed = BTreeMap<(u32, usize), Vec<f64>>;

/// The SDK's smoothing: each transition, and each event's sums for the TIC.
fn smooth_all(
    smoothing: Smoothing,
    series: &BTreeMap<u32, Vec<Series>>,
    event_blocks: &BTreeMap<u32, Vec<(usize, u32)>>,
    tic: &[f64],
) -> Result<(Smoothed, Vec<f64>)> {
    let mut work = 0;
    let mut smoothed_tic = vec![0.0; tic.len()];
    for blocks in event_blocks.values() {
        let t: Vec<u32> = blocks.iter().map(|&(_, t)| t).collect();
        let y: Vec<f64> = blocks.iter().map(|&(k, _)| tic[k]).collect();
        for (&(k, _), y) in blocks.iter().zip(smoothing.apply(&t, &y, &mut work)?) {
            smoothed_tic[k] = y;
        }
    }
    let mut smoothed = BTreeMap::new();
    for (&event, channels) in series {
        for (ch, (_, _, points)) in channels.iter().enumerate() {
            let (t, y): (Vec<u32>, Vec<f64>) =
                points.iter().map(|&(t, y)| (t, f64::from(y))).unzip();
            smoothed.insert((event, ch), smoothing.apply(&t, &y, &mut work)?);
        }
    }
    Ok((smoothed, smoothed_tic))
}

impl SrmFile {
    /// Opens a triple-quadrupole `.lcd` (storage `TLM Raw Data`) and decodes every block.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref();
        let mut c =
            cfb::open(path).map_err(|e| malformed(format!("not an OLE2 compound file ({e})")))?;
        if !c.is_stream("/TLM Raw Data/MS Raw Data") {
            return Err(unsupported(
                "no TLM Raw Data/MS Raw Data stream (not triple-quadrupole data)",
            ));
        }
        // every verified file (LCMS-8040, 8050 and 8060) has the LCMS-3030 family's method
        // storage; another family's TLM layout was not checked against an oracle
        let mut warnings = Vec::new();
        if !c.is_storage(METHOD_STORAGE) {
            warnings.push(format!(
                "no {METHOD_STORAGE}: not an LCMS-8040, 8050 or 8060, the models compared with msconvert"
            ));
        }
        let method = parse_mass_parameters(&mass_parameters(&mut c)?, &mut warnings)?;
        if let Some((event, e)) = method.iter().find(|(_, e)| e.mode != SRM_MODE) {
            return Err(unsupported(format!(
                "event {event} is not SRM (scan mode {:#04x}); ScanFile reads triple-quadrupole scans",
                e.mode
            )));
        }
        let idx = read_stream(&mut c, "/TLM Raw Data/Spectrum Index")?;
        let raw = read_stream(&mut c, "/TLM Raw Data/MS Raw Data")?;
        if idx.is_empty() || !idx.len().is_multiple_of(INDEX_RECORD) {
            return Err(malformed(format!(
                "TLM Raw Data/Spectrum Index size {} is not a multiple of {INDEX_RECORD}",
                idx.len()
            )));
        }

        // event -> channels
        let mut series: BTreeMap<u32, Vec<Series>> = BTreeMap::new();
        let mut polarities: BTreeMap<u32, Polarity> = BTreeMap::new();
        let mut tic: (Vec<f64>, Vec<f64>) = (Vec::new(), Vec::new());
        // per event: its blocks' positions in the TIC and times (ms)
        let mut event_blocks: BTreeMap<u32, Vec<(usize, u32)>> = BTreeMap::new();
        for k in 0..idx.len() / INDEX_RECORD {
            let r = &idx[k * INDEX_RECORD..];
            let size = u32_at(r, 0) as usize;
            let event = u32_at(r, 4);
            let offset = usize::try_from(u64_at(r, 8)).unwrap_or(usize::MAX);
            let what = format!("TLM block {}", k + 1);
            if offset.checked_add(size).is_none_or(|end| end > raw.len()) {
                return Err(malformed(format!("{what}: past the end of MS Raw Data")));
            }
            let block = parse_block(&raw[offset..offset + size], &what)?;
            let t = block.time;
            if block.event != event {
                return Err(malformed(format!("{what}: event differs from the index")));
            }
            let channels = &method
                .get(&event)
                .ok_or_else(|| {
                    unsupported(format!(
                        "{what}: event {event} is not in the mass parameters"
                    ))
                })?
                .channels;
            let n = block.channels.len();
            if n != channels.len() {
                return Err(unsupported(format!(
                    "{what}: {n} channels, the mass parameters list {} for event {event}",
                    channels.len()
                )));
            }
            let polarity = block_polarity(block.mode, &what)?;
            // the sign of the collision energies says the same
            let sign = match polarity {
                Polarity::Positive => -1,
                Polarity::Negative => 1,
            };
            if *polarities.entry(event).or_insert(polarity) != polarity
                || channels.iter().any(|&(_, _, ce)| ce.signum() == -sign)
            {
                return Err(unsupported(format!(
                    "{what}: the polarity of event {event} is not clear"
                )));
            }
            let ser = series
                .entry(event)
                .or_insert_with(|| vec![(0, 0, Vec::new()); n]);
            let mut sum = 0u64;
            for (ch, (s, &(q1, q3, y))) in ser.iter_mut().zip(&block.channels).enumerate() {
                let y = y & INTENSITY;
                if s.2.is_empty() {
                    let (mq1, mq3, _) = channels[ch];
                    if !q_agrees(q1, mq1) || !q_agrees(q3, mq3) {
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
            event_blocks.entry(event).or_default().push((k, t));
            tic.0.push(f64::from(t) * TIME_MULTIPLIER);
            tic.1.push(sum as f64);
        }
        // a run stopped before a scheduled window opened
        let never: Vec<String> = method
            .iter()
            .filter(|(e, _)| !series.contains_key(e))
            .map(|(e, event)| format!("{e} ({} transitions)", event.channels.len()))
            .collect();
        if !never.is_empty() {
            warnings.push(format!(
                "SRM events left out, no data was acquired for them: {}",
                never.join(", ")
            ));
        }

        // the SDK's smoothing: each transition, and each event's sum for the TIC
        let settings = c
            .is_stream(SETTINGS_STREAM)
            .then(|| read_stream(&mut c, SETTINGS_STREAM))
            .transpose()?;
        let smoothed = Smoothing::parse(settings.as_deref())
            .and_then(|smoothing| smooth_all(smoothing, &series, &event_blocks, &tic.1));
        let (mut smoothed_series, smoothed_tic) = match smoothed {
            Ok(smoothed) => smoothed,
            Err(e) => {
                warnings.push(format!(
                    "SRM chromatograms and the TIC hold the stored counts, not smoothed as msconvert's: {e}"
                ));
                (BTreeMap::new(), tic.1.clone())
            }
        };

        let mut transitions = Vec::new();
        let mut chromatograms = Vec::new();
        let mut smoothed = Vec::new();
        for (si, window) in segments(&method).into_iter().enumerate() {
            for (&e, event) in method.iter().filter(|(_, event)| event.window == window) {
                let Some(channels) = series.get(&e) else {
                    continue;
                };
                for (ch, (q1, q3, pts)) in channels.iter().enumerate() {
                    let ce = event.channels[ch].2;
                    transitions.push(SrmTransition {
                        q1: (u64::from(*q1) * BLOCK_MZ_UNITS) as f64 * MASS_MULTIPLIER,
                        q3: (u64::from(*q3) * BLOCK_MZ_UNITS) as f64 * MASS_MULTIPLIER,
                        channel: ch as u32 + 1,
                        event: e,
                        segment: si as u32 + 1,
                        collision_energy: f64::from(ce.unsigned_abs()) / 1000.0,
                        polarity: polarities[&e],
                    });
                    let ms: Vec<u32> = pts.iter().map(|&(t, _)| t).collect();
                    let stored: Vec<f64> = pts.iter().map(|&(_, y)| f64::from(y)).collect();
                    smoothed.push(
                        smoothed_series
                            .remove(&(e, ch))
                            .unwrap_or_else(|| stored.clone()),
                    );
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
            warnings,
            system_name,
            analysis_date,
            transitions,
            chromatograms,
            tic,
            smoothed,
            smoothed_tic,
        })
    }

    /// Instrument, start time and acquisition type, as the file states them.
    pub fn info(&self) -> RunInfo {
        crate::run_info(&self.system_name, self.analysis_date, AcquisitionType::Srm)
    }

    /// Always 0: SRM files hold chromatograms ([`transitions`](Self::transitions)), no spectra.
    pub fn len(&self) -> usize {
        0
    }

    /// True when there is no scan to read.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// What was wrong, lost or left out, as far as it is known once the file is open.
    pub fn warnings(&self) -> &[String] {
        &self.warnings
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

    /// Windows of MSV000080304 and MTBLS15755 in event order, and msconvert's segment order.
    #[test]
    fn segments_in_the_sdks_order() {
        let order = |windows: &[(u32, u32)]| {
            let method = windows
                .iter()
                .enumerate()
                .map(|(i, &window)| {
                    let channels = Vec::new();
                    (
                        i as u32,
                        Event {
                            window,
                            channels,
                            ..Default::default()
                        },
                    )
                })
                .collect();
            segments(&method)
        };
        assert_eq!(order(&[]), []);
        assert_eq!(
            order(&[(0, 300), (0, 1920), (300, 600), (540, 900), (660, 900)]),
            [(0, 1920), (0, 300), (300, 600), (540, 900), (660, 900)]
        );
        assert_eq!(
            order(&[
                (0, 180),
                (0, 240),
                (0, 660),
                (0, 1500),
                (60, 720),
                (180, 600),
                (180, 660),
                (180, 780),
                (240, 480),
                (240, 660),
                (240, 720),
                (660, 1200),
                (780, 1200),
            ]),
            [
                (0, 660),
                (0, 1500),
                (0, 240),
                (0, 180),
                (60, 720),
                (180, 600),
                (180, 780),
                (180, 660),
                (240, 480),
                (240, 660),
                (240, 720),
                (660, 1200),
                (780, 1200),
            ]
        );
    }

    #[test]
    fn sort_as_sdk_sorts() {
        for n in 0..60u32 {
            for step in [1, 3, 7, 11] {
                let mut a: Vec<u32> = (0..n).map(|i| i * step % 13).collect();
                let mut sorted = a.clone();
                sorted.sort_unstable();
                sort_as_sdk(&mut a, |&x| x);
                assert_eq!(a, sorted);
            }
        }
    }

    #[test]
    fn inflate_stops_at_the_claimed_size() {
        assert_eq!(inflate(&ZEROS_4096, 4096, "t").unwrap().len(), 4096);
        // a header claiming less than the data expands to is refused, not inflated in full
        assert!(inflate(&ZEROS_4096, 100, "t").is_err());
    }

    #[test]
    fn only_the_verified_block_modes_are_read() {
        for (mode, polarity) in [
            (0x0D18, Polarity::Positive),
            (0xDD1A, Polarity::Positive),
            (0x0D19, Polarity::Negative),
            (0xCD1B, Polarity::Negative),
        ] {
            assert_eq!(block_polarity(mode, "t").unwrap(), polarity, "{mode:#06x}");
        }
        for mode in [0x0D1C, 0x0000, 0xA041] {
            assert!(block_polarity(mode, "t").is_err(), "{mode:#06x}");
        }
    }

    #[test]
    fn old_blocks() {
        let mut b = vec![0u8; OLD_BLOCK_HEADER + 2 * OLD_BLOCK_CHANNEL];
        for (at, value) in [
            (0, 41303),
            (12, 2),
            (OLD_BLOCK_MODE, 0x007C_0D19),
            (288, 40),
            (292, 2),
            (296, 18105),
            (300, 10100),
            (312, 7),
        ] {
            b[at..at + 4].copy_from_slice(&u32::to_le_bytes(value));
        }
        let block = parse_block(&b, "t").unwrap();
        assert_eq!((block.time, block.event, block.mode), (41303, 2, 0x0D19));
        assert_eq!(block.channels, [(18105, 10100, 7), (0, 0, 0)]);
        for cut in [0, 11, 100, 295, 315] {
            assert!(parse_block(&b[..cut], "t").is_err(), "{cut}");
        }
    }

    #[test]
    fn inflate_refuses_a_huge_claim() {
        assert!(inflate(&ZEROS_4096, u32::MAX as usize, "t").is_err());
    }
}
