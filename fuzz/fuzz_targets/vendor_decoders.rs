#![no_main]
//! Fuzzes the vendor readers' byte-slice decoders: Agilent LZF, MSPeak and profile blocks,
//! Bruker BAF record chains and packed profiles. The first byte picks the decoder, the next
//! two a count where the decoder takes one; the rest is the block.
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if data.len() < 3 {
        return;
    }
    let n = u16::from_le_bytes([data[1], data[2]]) as usize;
    let body = &data[3..];
    match data[0] % 6 {
        0 => {
            let _ = rawbridge_agilent::lzf::lzf_decode(body, n);
        }
        1 => {
            let _ = rawbridge_agilent::layout::decode_peaks(body, n);
        }
        2 => {
            let _ = rawbridge_agilent::layout::decode_quad_profile(body, n);
        }
        3 => {
            let _ = rawbridge_agilent::layout::decode_ims_profile(body);
        }
        4 => {
            let _ = rawbridge_bruker::baf::baf::records::walk(body, n.min(body.len()), body.len());
        }
        _ => {
            let _ = rawbridge_bruker::baf::baf::spectrum::decode_packed(body);
        }
    }
});
