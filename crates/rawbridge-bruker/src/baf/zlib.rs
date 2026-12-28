//! zlib inflation for the BAF profile coding that stores zlib-compressed float32 samples. The
//! same contract as `openreadout-codecs` 0.5.0 `zlib_decode` (flate2, pure-Rust backend), which
//! this crate does not depend on.

use std::io::Read;

/// Inflate a zlib stream, reading at most `limit` bytes of output.
pub fn zlib_decode(data: &[u8], limit: usize) -> std::io::Result<Vec<u8>> {
    let mut out = Vec::with_capacity(limit.min(64 << 20));
    flate2::read::ZlibDecoder::new(data)
        .take(limit as u64)
        .read_to_end(&mut out)?;
    Ok(out)
}
