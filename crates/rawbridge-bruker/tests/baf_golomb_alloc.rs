//! Allocation of the 0xBCA2 exponential-Golomb packed profile decoder on synthetic records.
//!
//! The header's sample count is checked against what the bit stream can hold (the first sample
//! is one byte, every later one at least 6 bits) before any buffer is sized from it, so a
//! profile of a few bytes that declares millions of samples is refused without allocating for
//! them. The heap high-water mark comes from a counting global allocator; this file holds one
//! test so that nothing else allocates beside it.
#![cfg(feature = "baf")]

use peak_alloc::PeakAlloc;
use rawbridge_bruker::baf::baf::spectrum::{GOLOMB_MARKER, MAX_SAMPLES, decode_packed};

#[global_allocator]
static PEAK: PeakAlloc = PeakAlloc;

/// Most heap one decode of these (at most a few hundred bytes of) records may take.
const LIMIT: usize = 1 << 20;

/// Bits written most significant first.
struct W(Vec<u8>, usize);

impl W {
    fn put(&mut self, v: u64, n: u32) {
        for i in (0..n).rev() {
            if self.1.is_multiple_of(8) {
                self.0.push(0);
            }
            let last = self.0.len() - 1;
            self.0[last] |= (((v >> i) & 1) as u8) << (7 - self.1 % 8);
            self.1 += 1;
        }
    }
}

fn header(n: u32) -> Vec<u8> {
    let mut d = Vec::new();
    d.extend_from_slice(&GOLOMB_MARKER.to_le_bytes());
    d.extend_from_slice(&n.to_le_bytes());
    d.extend_from_slice(&1u32.to_le_bytes());
    d
}

/// Heap high-water mark of one decode, and whether it succeeded.
fn decode_peak(d: &[u8]) -> (usize, bool) {
    PEAK.reset_peak_usage();
    let base = PEAK.current_usage();
    let ok = decode_packed(d).is_ok();
    (PEAK.peak_usage().saturating_sub(base), ok)
}

#[test]
fn golomb_sample_count_is_bounded_by_the_stream() {
    // 13 bytes (header and a first sample of 0) declaring the most samples a profile may have.
    let mut tiny = header(MAX_SAMPLES as u32);
    tiny.push(0);
    assert_eq!(tiny.len(), 13);
    let (peak, ok) = decode_peak(&tiny);
    assert!(!ok);
    assert!(peak < LIMIT, "a 13-byte profile allocated {peak} bytes");
    assert_eq!(decode_packed(&tiny).unwrap_err().exit_code(), 4);

    // A valid profile of 40 samples (codes of 6 to 12 bits), then seeded mutations of it: bytes
    // overwritten, flipped, cut or appended, sample counts changed. None panics or allocates
    // more than the limit.
    let mut base = header(40);
    let mut w = W(vec![0], 8);
    for k in 0..39u64 {
        let q = (k % 7) as u32;
        w.put(0, q);
        w.put(1, 1);
        w.put(k * 2654435761 % (1 << (5 + q)), 5 + q);
    }
    base.extend_from_slice(&w.0);
    assert_eq!(decode_packed(&base).unwrap().len(), 40);
    // The fewest bits per sample: 40 samples of 6 bits after the first byte fit 39 * 6 bits.
    let mut tight = header(40);
    let mut w = W(vec![0], 8);
    for _ in 0..39 {
        w.put(0b1_00000, 6);
    }
    tight.extend_from_slice(&w.0);
    assert_eq!(decode_packed(&tight).unwrap(), vec![0i64; 40]);
    // One more sample than those bits can hold is corrupt.
    tight[4..8].copy_from_slice(&41u32.to_le_bytes());
    assert_eq!(decode_packed(&tight).unwrap_err().exit_code(), 4);

    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut worst = 0;
    for _ in 0..20_000 {
        let mut d = base.clone();
        for _ in 0..1 + next() % 4 {
            let r = next();
            let at = (r as usize >> 8) % d.len();
            match r % 5 {
                0 => d[at] = (r >> 40) as u8,
                1 => d[at] ^= 1 << ((r >> 40) % 8),
                2 => d.truncate(at),
                3 => d.extend_from_slice(&(r >> 16).to_le_bytes()),
                _ => {
                    if d.len() >= 8 {
                        let n = [0u32, 1, 41, 1 << 20, MAX_SAMPLES as u32, u32::MAX]
                            [(r >> 40) as usize % 6];
                        d[4..8].copy_from_slice(&n.to_le_bytes());
                    }
                }
            }
            if d.is_empty() {
                break;
            }
        }
        let (peak, _) = decode_peak(&d);
        worst = worst.max(peak);
    }
    assert!(worst < LIMIT, "a mutated profile allocated {worst} bytes");
}
