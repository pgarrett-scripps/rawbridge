// Ported from ProteoWizard pwiz/data/msdata/MSNumpress.cpp at ed8dc8a (Apache-2.0). See NOTICE.
//
// MSNumpress was written by Johan Teleman (Copyright 2013, Apache-2.0); the pwiz copy is the
// reference here. The port keeps the C++ integer arithmetic (wrapping, truncation, and the
// big-endian fixed-point header) so encodings match pwiz byte for byte.

//! MS-Numpress lossy numeric compression: linear prediction, positive integer and short
//! logged float.

use std::fmt;

/// Failure while decoding a numpress byte stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NumpressError(pub &'static str);

impl fmt::Display for NumpressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MS-Numpress: {}", self.0)
    }
}

impl std::error::Error for NumpressError {}

// ---------------------------------------------------------------------------------------------
// C++ conversion semantics.
//
// pwiz is built with MSVC for x64. A double converted to an unsigned integer is defined in C++
// only when it is in range; for the out-of-range cases these helpers follow what the x64
// cvttsd2si instruction does, which is what MSVC emits. pwiz's error check rejects such
// encodings anyway, so they only matter for which values fall back to plain encoding.
// ---------------------------------------------------------------------------------------------

/// `(unsigned long long) v`
fn f64_to_u64(v: f64) -> u64 {
    if (0.0..18_446_744_073_709_551_616.0).contains(&v) {
        v as u64
    } else if (-9_223_372_036_854_775_808.0..0.0).contains(&v) {
        (v as i64) as u64
    } else {
        0x8000_0000_0000_0000
    }
}

/// `(unsigned short) v`, done by MSVC through a 32-bit signed conversion.
fn f64_to_u16(v: f64) -> u16 {
    let i = if (-2_147_483_648.0..2_147_483_648.0).contains(&v) {
        v as i32
    } else {
        i32::MIN
    };
    i as u16
}

// ---------------------------------------------------------------------------------------------
// Fixed point header: 8 bytes, most significant byte first.
//
// MSNumpress.cpp's is_big_endian() returns true on little-endian hosts, so on every machine
// the header bytes are the IEEE-754 double in big-endian order.
// ---------------------------------------------------------------------------------------------

/// Write `fixed_point` as the 8-byte numpress header.
pub fn encode_fixed_point(fixed_point: f64, result: &mut Vec<u8>) {
    result.extend_from_slice(&fixed_point.to_be_bytes());
}

/// Read the 8-byte numpress header.
pub fn decode_fixed_point(data: &[u8]) -> Option<f64> {
    let bytes: [u8; 8] = data.get(..8)?.try_into().ok()?;
    Some(f64::from_be_bytes(bytes))
}

// ---------------------------------------------------------------------------------------------
// Half-byte integer coding.
// ---------------------------------------------------------------------------------------------

/// Encode `x` as 1 to 9 half-bytes appended to `res` (one half-byte per element, low nibble).
fn encode_int(x: i32, res: &mut Vec<u8>) {
    let mask: i32 = 0xf000_0000_u32 as i32;
    let init = (x & mask) as u32;

    if init == 0 {
        let mut l = 8;
        for i in 0..8 {
            let m = mask >> (4 * i);
            if x & m != 0 {
                l = i;
                break;
            }
        }
        res.push(l as u8);
        for i in l..8 {
            res.push((x >> (4 * (i - l))) as u8);
        }
    } else if init == mask as u32 {
        let mut l = 7;
        for i in 0..8 {
            let m = mask >> (4 * i);
            if x & m != m {
                l = i;
                break;
            }
        }
        res.push((l + 8) as u8);
        for i in l..8 {
            res.push((x >> (4 * (i - l))) as u8);
        }
    } else {
        res.push(0);
        for i in 0..8 {
            res.push((x >> (4 * i)) as u8);
        }
    }
}

/// Cursor over half-bytes, high nibble first.
struct HalfByteReader<'a> {
    data: &'a [u8],
    di: usize,
    half: bool,
}

impl HalfByteReader<'_> {
    fn next(&mut self) -> Result<u8, NumpressError> {
        let byte = *self
            .data
            .get(self.di)
            .ok_or(NumpressError("truncated half-byte stream"))?;
        let hb = if self.half {
            self.di += 1;
            byte & 0xf
        } else {
            byte >> 4
        };
        self.half = !self.half;
        Ok(hb)
    }

    /// Lossless reverse of `encode_int`.
    fn decode_int(&mut self) -> Result<i32, NumpressError> {
        let head = self.next()?;
        let mut res: i32 = 0;
        let n = if head <= 8 {
            head as u32
        } else {
            let n = (head - 8) as u32;
            let mask: i32 = 0xf000_0000_u32 as i32;
            for i in 0..n {
                res |= mask >> (4 * i);
            }
            n
        };
        if n == 8 {
            return Ok(res);
        }
        for i in n..8 {
            let hb = self.next()?;
            res |= (hb as i32) << ((i - n) * 4);
        }
        Ok(res)
    }

    /// pwiz stops when the last byte holds only a padding half-byte, which is any low nibble
    /// other than 0x8 (0x8 is the complete encoding of the integer zero).
    fn at_padding(&self) -> bool {
        self.di + 1 == self.data.len() && self.half && (self.data[self.di] & 0xf) != 0x8
    }
}

/// Append half-bytes to `result`, two per byte, carrying an odd leftover.
fn flush_half_bytes(half_bytes: &mut Vec<u8>, result: &mut Vec<u8>) {
    let mut hbi = 1;
    while hbi < half_bytes.len() {
        result.push((half_bytes[hbi - 1] << 4) | (half_bytes[hbi] & 0xf));
        hbi += 2;
    }
    if !half_bytes.len().is_multiple_of(2) {
        let last = half_bytes[half_bytes.len() - 1];
        half_bytes.clear();
        half_bytes.push(last);
    } else {
        half_bytes.clear();
    }
}

// ---------------------------------------------------------------------------------------------
// Linear prediction.
// ---------------------------------------------------------------------------------------------

/// Largest fixed point that keeps every linear-prediction residual within 32 bits.
pub fn optimal_linear_fixed_point(data: &[f64]) -> f64 {
    match data.len() {
        0 => 0.0,
        1 => (2_147_483_647.0 / data[0]).floor(),
        _ => {
            let mut max_double = data[0].max(data[1]);
            for i in 2..data.len() {
                let extrapol = data[i - 1] + (data[i - 1] - data[i - 2]);
                let diff = data[i] - extrapol;
                max_double = max_double.max((diff.abs() + 1.0).ceil());
            }
            (2_147_483_647.0 / max_double).floor()
        }
    }
}

/// Fixed point that achieves absolute accuracy `mass_acc`, 0 for fewer than three values,
/// or -1 when 32-bit residuals cannot reach that accuracy.
pub fn optimal_linear_fixed_point_mass(data: &[f64], mass_acc: f64) -> f64 {
    if data.len() < 3 {
        return 0.0;
    }
    let max_fp = 0.5 / mass_acc;
    let max_fp_overflow = optimal_linear_fixed_point(data);
    if max_fp > max_fp_overflow {
        return -1.0;
    }
    max_fp
}

/// Encode with linear prediction. `fixed_point == 0` derives the optimal value.
pub fn encode_linear(data: &[f64], fixed_point: f64) -> Vec<u8> {
    let fixed_point = if fixed_point == 0.0 {
        optimal_linear_fixed_point(data)
    } else {
        fixed_point
    };
    let mut result = Vec::with_capacity(data.len() * 5 + 16);
    encode_fixed_point(fixed_point, &mut result);
    if data.is_empty() {
        return result;
    }

    let mut ints = [0u64; 3];
    ints[1] = f64_to_u64(data[0] * fixed_point + 0.5);
    result.extend_from_slice(&(ints[1] as u32).to_le_bytes());
    if data.len() == 1 {
        return result;
    }
    ints[2] = f64_to_u64(data[1] * fixed_point + 0.5);
    result.extend_from_slice(&(ints[2] as u32).to_le_bytes());

    let mut half_bytes = Vec::with_capacity(10);
    for &d in &data[2..] {
        ints[0] = ints[1];
        ints[1] = ints[2];
        ints[2] = f64_to_u64(d * fixed_point + 0.5);
        let extrapol = ints[1].wrapping_add(ints[1].wrapping_sub(ints[0]));
        let diff = ints[2].wrapping_sub(extrapol) as i32;
        encode_int(diff, &mut half_bytes);
        flush_half_bytes(&mut half_bytes, &mut result);
    }
    if half_bytes.len() == 1 {
        result.push(half_bytes[0] << 4);
    }
    result
}

/// Decode a linear-prediction byte stream.
pub fn decode_linear(data: &[u8]) -> Result<Vec<f64>, NumpressError> {
    let fixed_point =
        decode_fixed_point(data).ok_or(NumpressError("linear: fewer than 8 bytes"))?;
    if data.len() < 12 {
        return Err(NumpressError("linear: fewer than 12 bytes"));
    }
    let read_u32 = |at: usize| u32::from_le_bytes(data[at..at + 4].try_into().unwrap()) as i64;

    let mut result = Vec::with_capacity(data.len() * 2);
    let mut ints = [0i64; 3];
    ints[1] = read_u32(8);
    result.push(ints[1] as f64 / fixed_point);
    if data.len() == 12 {
        return Ok(result);
    }
    if data.len() < 16 {
        return Err(NumpressError("linear: truncated second value"));
    }
    ints[2] = read_u32(12);
    result.push(ints[2] as f64 / fixed_point);

    let mut reader = HalfByteReader {
        data,
        di: 16,
        half: false,
    };
    while reader.di < data.len() {
        ints[0] = ints[1];
        ints[1] = ints[2];
        if reader.at_padding() {
            break;
        }
        let diff = reader.decode_int()?;
        let extrapol = ints[1].wrapping_add(ints[1].wrapping_sub(ints[0]));
        let y = extrapol.wrapping_add(diff as i64);
        result.push(y as f64 / fixed_point);
        ints[2] = y;
    }
    Ok(result)
}

// ---------------------------------------------------------------------------------------------
// Positive integer compression.
// ---------------------------------------------------------------------------------------------

/// Encode values rounded to the nearest non-negative integer.
pub fn encode_pic(data: &[f64]) -> Vec<u8> {
    let mut result = Vec::with_capacity(data.len() * 5);
    let mut half_bytes = Vec::with_capacity(10);
    for &d in data {
        // size_t count = data[i] + 0.5; then passed to encodeInt(int)
        let count = f64_to_u64(d + 0.5) as i32;
        encode_int(count, &mut half_bytes);
        flush_half_bytes(&mut half_bytes, &mut result);
    }
    if half_bytes.len() == 1 {
        result.push(half_bytes[0] << 4);
    }
    result
}

/// Decode a positive-integer byte stream.
pub fn decode_pic(data: &[u8]) -> Result<Vec<f64>, NumpressError> {
    let mut result = Vec::with_capacity(data.len() * 2);
    let mut reader = HalfByteReader {
        data,
        di: 0,
        half: false,
    };
    while reader.di < data.len() {
        if reader.at_padding() {
            break;
        }
        result.push(reader.decode_int()? as f64);
    }
    Ok(result)
}

// ---------------------------------------------------------------------------------------------
// Short logged float.
// ---------------------------------------------------------------------------------------------

/// Largest fixed point that keeps `ln(x + 1) * fp` within 16 bits.
pub fn optimal_slof_fixed_point(data: &[f64]) -> f64 {
    if data.is_empty() {
        return 0.0;
    }
    let mut max_double = 1.0f64;
    for &d in data {
        max_double = max_double.max((d + 1.0).ln());
    }
    (65535.0 / max_double).floor()
}

/// Encode as 16-bit `ln(x + 1)` fixed point. `fixed_point == 0` derives the optimal value.
pub fn encode_slof(data: &[f64], fixed_point: f64) -> Vec<u8> {
    let fixed_point = if fixed_point == 0.0 {
        optimal_slof_fixed_point(data)
    } else {
        fixed_point
    };
    let mut result = Vec::with_capacity(data.len() * 2 + 8);
    encode_fixed_point(fixed_point, &mut result);
    for &d in data {
        let x = f64_to_u16((d + 1.0).ln() * fixed_point + 0.5);
        result.extend_from_slice(&x.to_le_bytes());
    }
    result
}

/// Decode a short-logged-float byte stream.
pub fn decode_slof(data: &[u8]) -> Result<Vec<f64>, NumpressError> {
    let fixed_point = decode_fixed_point(data).ok_or(NumpressError("slof: fewer than 8 bytes"))?;
    if !(data.len() - 8).is_multiple_of(2) {
        return Err(NumpressError("slof: odd payload length"));
    }
    Ok(data[8..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| (u16::from_le_bytes(c) as f64 / fixed_point).exp() - 1.0)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_int_round_trips_every_length() {
        let values = [
            0,
            1,
            -1,
            15,
            16,
            -16,
            255,
            -256,
            0x0fff_ffff,
            0x1000_0000,
            -0x1000_0000,
            i32::MAX,
            i32::MIN,
            123_456,
            -123_456,
        ];
        for &v in &values {
            let mut hb = Vec::new();
            encode_int(v, &mut hb);
            let mut bytes = Vec::new();
            flush_half_bytes(&mut hb, &mut bytes);
            if hb.len() == 1 {
                bytes.push(hb[0] << 4);
            }
            let mut r = HalfByteReader {
                data: &bytes,
                di: 0,
                half: false,
            };
            assert_eq!(r.decode_int().unwrap(), v, "value {v}");
        }
    }

    #[test]
    fn fixed_point_header_is_big_endian() {
        let mut out = Vec::new();
        encode_fixed_point(1.0, &mut out);
        assert_eq!(out, [0x3f, 0xf0, 0, 0, 0, 0, 0, 0]);
    }

    #[test]
    fn truncated_streams_are_errors() {
        assert!(decode_linear(&[0; 7]).is_err());
        assert!(decode_linear(&[0; 13]).is_err());
        assert!(decode_slof(&[0; 3]).is_err());
        assert!(decode_pic(&[0x01]).is_err());
    }
}
