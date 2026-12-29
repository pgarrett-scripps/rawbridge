// Ported from ProteoWizard pwiz/utility/misc/mzd.hpp at ed8dc8a. See NOTICE.
//
// mzd.hpp carries no licence header of its own; it is distributed in the pwiz repository,
// which is Apache-2.0. The byte layouts below are those of mzd.hpp.

//! Zstandard codecs used by pwiz: plain, byte-shuffled, and dictionary-encoded.
//!
//! All functions take and return little-endian element bytes; `width` is the element size
//! in bytes (4 or 8).

use std::collections::BTreeSet;

/// `ZSTD_defaultCLevel()`, the level pwiz compresses with.
pub const ZSTD_LEVEL: i32 = 3;

/// Zstandard codec failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ZstdError(pub String);

impl std::fmt::Display for ZstdError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Zstd: {}", self.0)
    }
}

impl std::error::Error for ZstdError {}

fn err(msg: impl Into<String>) -> ZstdError {
    ZstdError(msg.into())
}

/// Compress bytes as one Zstandard frame, with libzstd (the C library pwiz links, so the
/// bytes match pwiz's). Needs cargo feature `zstd-encode`.
#[cfg(feature = "zstd-encode")]
pub fn compress(bytes: &[u8]) -> Result<Vec<u8>, ZstdError> {
    zstd::bulk::compress(bytes, ZSTD_LEVEL).map_err(|e| err(e.to_string()))
}

/// Without cargo feature `zstd-encode` (no libzstd): writing zstd arrays is an error.
#[cfg(not(feature = "zstd-encode"))]
pub fn compress(_bytes: &[u8]) -> Result<Vec<u8>, ZstdError> {
    Err(err(
        "writing zstd-compressed arrays needs the C libzstd: rebuild with cargo feature \
         `zstd-encode` of rawbridge-msdata",
    ))
}

/// libzstd's default decoder window limit (`ZSTD_WINDOWLOG_LIMIT_DEFAULT` = 27, plus one byte):
/// frames that need a larger window fail here as they do in pwiz.
const MAX_WINDOW: u64 = (1 << 27) + 1;

/// Decompress all Zstandard frames in `bytes` (skippable frames are skipped), with ruzstd (pure
/// Rust). An empty input decodes to nothing. With `limit`, output beyond that many bytes is an
/// error and is never materialised.
pub fn decompress(bytes: &[u8], limit: Option<usize>) -> Result<Vec<u8>, ZstdError> {
    use ruzstd::decoding::StreamingDecoder;
    use ruzstd::decoding::errors::{FrameDecoderError, ReadFrameHeaderError};
    use std::io::Read;
    // One byte past the limit, so overflow is detected without decoding the rest.
    let cap = limit.map_or(u64::MAX, |l| (l as u64).saturating_add(1));
    let mut out = Vec::with_capacity(super::first_capacity(bytes.len(), limit));
    let mut input = bytes;
    while !input.is_empty() && (out.len() as u64) < cap {
        let decoder = match StreamingDecoder::new_with_max_window_size(&mut input, MAX_WINDOW) {
            Ok(d) => d,
            Err(FrameDecoderError::ReadFrameHeaderError(ReadFrameHeaderError::SkipFrame {
                length,
                ..
            })) => {
                input = input
                    .get(length as usize..)
                    .ok_or_else(|| err("skippable frame runs past the end of the data"))?;
                continue;
            }
            Err(e) => return Err(err(e.to_string())),
        };
        decoder
            .take(cap - out.len() as u64)
            .read_to_end(&mut out)
            .map_err(|e| err(e.to_string()))?;
    }
    if let Some(l) = limit
        && out.len() > l
    {
        return Err(err(format!(
            "stream decompresses beyond the {l} bytes the array length allows"
        )));
    }
    Ok(out)
}

/// Byte-shuffle: all first bytes of every element, then all second bytes, and so on.
fn transpose(bytes: &[u8], width: usize) -> Vec<u8> {
    let n = bytes.len() / width;
    let mut out = Vec::with_capacity(bytes.len());
    for i in 0..width {
        for j in 0..n {
            out.push(bytes[j * width + i]);
        }
    }
    out
}

fn reverse_transpose(buffer: &[u8], width: usize) -> Result<Vec<u8>, ZstdError> {
    if !buffer.len().is_multiple_of(width) {
        return Err(err(format!(
            "byte-shuffled buffer of {} bytes is not a multiple of {width}",
            buffer.len()
        )));
    }
    let n = buffer.len() / width;
    let mut out = vec![0u8; buffer.len()];
    for (i, &b) in buffer.iter().enumerate() {
        out[(i % n) * width + i / n] = b;
    }
    Ok(out)
}

/// Byte-shuffle then Zstandard-compress (MS:1003781).
pub fn byteshuffle_compress(bytes: &[u8], width: usize) -> Result<Vec<u8>, ZstdError> {
    compress(&transpose(bytes, width))
}

/// Reverse of [`byteshuffle_compress`].
pub fn byteshuffle_decompress(
    buffer: &[u8],
    width: usize,
    limit: Option<usize>,
) -> Result<Vec<u8>, ZstdError> {
    if buffer.is_empty() {
        return Ok(Vec::new());
    }
    reverse_transpose(&decompress(buffer, limit)?, width)
}

fn read_le(bytes: &[u8]) -> u64 {
    let mut v = 0u64;
    for (i, &b) in bytes.iter().enumerate() {
        v |= (b as u64) << (8 * i);
    }
    v
}

/// Width of the dictionary indices pwiz's encoder chooses for `n_values` distinct values.
///
/// pwiz's decoder tests `n_values < 255` (and so on) where its encoder tests `<=`, so pwiz
/// cannot read back its own arrays with exactly 255 or 65535 distinct values. This follows
/// the encoder, so those arrays decode correctly here.
fn index_width(n_values: u64) -> usize {
    if n_values <= u8::MAX as u64 {
        1
    } else if n_values <= u16::MAX as u64 {
        2
    } else if n_values <= u32::MAX as u64 {
        4
    } else {
        8
    }
}

/// Dictionary-encode (sorted distinct values, then indices, each byte-shuffled), then
/// Zstandard-compress (MS:1003782).
pub fn dict_compress(bytes: &[u8], width: usize) -> Result<Vec<u8>, ZstdError> {
    let codes: Vec<u64> = bytes.chunks_exact(width).map(read_le).collect();
    let sorted: Vec<u64> = codes
        .iter()
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let n_values = sorted.len() as u64;
    let k = index_width(n_values);

    let mut dict = Vec::with_capacity(16 + bytes.len() * 2);
    let offset = width as u64 * n_values + 16;
    dict.extend_from_slice(&offset.to_le_bytes());
    dict.extend_from_slice(&n_values.to_le_bytes());

    let mut value_bytes = Vec::with_capacity(sorted.len() * width);
    for &v in &sorted {
        value_bytes.extend_from_slice(&v.to_le_bytes()[..width]);
    }
    dict.extend_from_slice(&transpose(&value_bytes, width));

    let mut index_bytes = Vec::with_capacity(codes.len() * k);
    for c in &codes {
        let idx = sorted.binary_search(c).expect("value is in dictionary") as u64;
        index_bytes.extend_from_slice(&idx.to_le_bytes()[..k]);
    }
    dict.extend_from_slice(&transpose(&index_bytes, k));
    compress(&dict)
}

/// Reverse of [`dict_compress`]. `limit` caps the decompressed dictionary stream.
pub fn dict_decompress(
    buffer: &[u8],
    width: usize,
    limit: Option<usize>,
) -> Result<Vec<u8>, ZstdError> {
    if buffer.is_empty() {
        return Ok(Vec::new());
    }
    let data = decompress(buffer, limit)?;
    if data.len() < 16 {
        if data.is_empty() {
            return Ok(Vec::new());
        }
        return Err(err(
            "Buffer less than 16 bytes long, invalid dictionary buffer",
        ));
    }
    let offset = read_le(&data[0..8]);
    let n_values = read_le(&data[8..16]);
    if (data.len() as u64) < offset || offset < 16 {
        return Err(err(
            "Buffer less than value offsets, invalid dictionary buffer",
        ));
    }
    if n_values == 0 {
        return Ok(Vec::new());
    }
    let offset = offset as usize;
    let value_size = (offset - 16) as u64 / n_values;
    if value_size != width as u64 {
        return Err(err(format!(
            "dictionary value size {value_size} does not match element size {width}"
        )));
    }
    let values = reverse_transpose(&data[16..offset], width)?;
    let k = index_width(n_values);
    let indices = reverse_transpose(&data[offset..], k)?;

    let mut out = Vec::with_capacity(indices.len() / k * width);
    for idx in indices.chunks_exact(k).map(read_le) {
        if idx >= n_values {
            return Err(err(format!(
                "Malformed dictionary, decoded index {idx} but dictionary contains only {n_values} values"
            )));
        }
        let at = idx as usize * width;
        out.extend_from_slice(&values[at..at + width]);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transpose_round_trip() {
        let bytes: Vec<u8> = (0..24).collect();
        let t = transpose(&bytes, 8);
        assert_eq!(&t[..3], &[0, 8, 16]);
        assert_eq!(reverse_transpose(&t, 8).unwrap(), bytes);
    }

    #[test]
    fn decompression_is_capped() {
        let c = compress(&[0u8; 4096]).unwrap();
        assert_eq!(decompress(&c, Some(4096)).unwrap().len(), 4096);
        assert!(decompress(&c, Some(4095)).is_err());
    }

    #[test]
    fn dict_round_trip_at_index_width_boundaries() {
        for n in [1usize, 254, 255, 256, 300] {
            let bytes: Vec<u8> = (0..n * 3)
                .flat_map(|i| ((i % n) as f32).to_le_bytes())
                .collect();
            let c = dict_compress(&bytes, 4).unwrap();
            assert_eq!(dict_decompress(&c, 4, None).unwrap(), bytes, "n = {n}");
        }
    }
}
