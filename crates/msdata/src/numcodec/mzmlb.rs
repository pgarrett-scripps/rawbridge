// Ported from ProteoWizard pwiz/data/msdata/IO.cpp at ed8dc8a (Apache-2.0). See NOTICE.
// (writeMzMLbExtra<BinaryDataArray> and HandlerBinaryDataArray::predict)

//! Mantissa truncation and delta/linear prediction.
//!
//! pwiz applies these only when writing mzMLb, and only to non-numpress float arrays: the
//! mzML writer ignores `--mzTruncation`, `--intenTruncation`, `--mzDelta`, `--mzLinear`,
//! `--intenDelta` and `--intenLinear`. Readers undo the prediction with [`unpredict`]
//! whenever the array carries MS:1003089 or MS:1003090, in mzML or mzMLb.

use crate::numcodec::{Error, Precision, Prediction};

/// Values to store in an mzMLb `_float` or `_double` dataset.
#[derive(Debug, Clone, PartialEq)]
pub enum TypedArray {
    /// 32-bit dataset (`<array>_float`).
    Float(Vec<f32>),
    /// 64-bit dataset (`<array>_double`).
    Double(Vec<f64>),
}

/// Truncate the mantissa (or round to integers when `truncation == -1`), then apply the
/// prediction, exactly as pwiz's mzMLb writer does.
///
/// A truncation of at least the element width (32 or 64 bits) is undefined behaviour in pwiz
/// and an error here.
pub fn truncate_and_predict(
    data: &[f64],
    precision: Precision,
    truncation: i32,
    prediction: Prediction,
) -> Result<TypedArray, Error> {
    let bits = match precision {
        Precision::Bits32 => 32,
        Precision::Bits64 => 64,
    };
    if truncation >= bits {
        return Err(Error::UnsupportedMode(format!(
            "--mzTruncation/--intenTruncation {truncation} must be less than {bits} for {bits}-bit arrays"
        )));
    }
    Ok(match precision {
        Precision::Bits32 => {
            let mut v: Vec<f32> = if truncation > 0 {
                // pwiz's mask is an `unsigned long`, 32 bits on Windows.
                let mask = !1u32
                    .checked_shl(truncation as u32)
                    .unwrap_or(0)
                    .wrapping_sub(1);
                data.iter()
                    .map(|&d| f32::from_bits((d as f32).to_bits() & mask))
                    .collect()
            } else if truncation == -1 {
                data.iter().map(|&d| (d as f32).round()).collect()
            } else {
                data.iter().map(|&d| d as f32).collect()
            };
            match prediction {
                Prediction::Delta if !v.is_empty() => {
                    let mut previous = v[0];
                    for i in 1..v.len() {
                        v[i] = v[0] + v[i] - previous;
                        previous = v[i] + previous - v[0];
                    }
                }
                Prediction::Linear if v.len() > 1 => {
                    let mut previous2 = v[0];
                    let mut previous1 = v[1];
                    for i in 2..v.len() {
                        // `v[1] + v[i]` is float; `2.0 * previous1` promotes the rest to double.
                        v[i] = ((v[1] + v[i]) as f64 - 2.0 * previous1 as f64 + previous2 as f64)
                            as f32;
                        let t = previous1;
                        previous1 = v[i] + 2.0f32 * previous1 - previous2 - v[1];
                        previous2 = t;
                    }
                }
                _ => {}
            }
            TypedArray::Float(v)
        }
        Precision::Bits64 => {
            let mut v: Vec<f64> = if truncation > 0 {
                let mask = !1u64
                    .checked_shl(truncation as u32)
                    .unwrap_or(0)
                    .wrapping_sub(1);
                data.iter()
                    .map(|&d| f64::from_bits(d.to_bits() & mask))
                    .collect()
            } else if truncation == -1 {
                data.iter().map(|&d| d.round()).collect()
            } else {
                data.to_vec()
            };
            match prediction {
                Prediction::Delta if !v.is_empty() => {
                    let mut previous = v[0];
                    for i in 1..v.len() {
                        v[i] = v[0] + v[i] - previous;
                        previous = v[i] + previous - v[0];
                    }
                }
                Prediction::Linear if v.len() > 1 => {
                    let mut previous2 = v[0];
                    let mut previous1 = v[1];
                    for i in 2..v.len() {
                        v[i] = v[1] + v[i] - 2.0 * previous1 + previous2;
                        let t = previous1;
                        previous1 = v[i] + 2.0 * previous1 - previous2 - v[1];
                        previous2 = t;
                    }
                }
                _ => {}
            }
            TypedArray::Double(v)
        }
    })
}

/// Undo delta or linear prediction in place, as pwiz's reader does after decoding.
pub fn unpredict(data: &mut [f64], precision: Precision, prediction: Prediction) {
    match (prediction, precision) {
        (Prediction::Delta, Precision::Bits32) => {
            for i in 2..data.len() {
                data[i] = (data[i] as f32 + data[i - 1] as f32 - data[0] as f32) as f64;
            }
        }
        (Prediction::Delta, Precision::Bits64) => {
            for i in 2..data.len() {
                data[i] = data[i] + data[i - 1] - data[0];
            }
        }
        (Prediction::Linear, Precision::Bits32) => {
            for i in 2..data.len() {
                data[i] = (data[i] as f32 + 2.0f32 * data[i - 1] as f32
                    - data[i - 2] as f32
                    - data[1] as f32) as f64;
            }
        }
        (Prediction::Linear, Precision::Bits64) => {
            for i in 2..data.len() {
                data[i] = data[i] + 2.0 * data[i - 1] - data[i - 2] - data[1];
            }
        }
        (Prediction::None, _) => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn widen(t: TypedArray) -> Vec<f64> {
        match t {
            TypedArray::Float(v) => v.into_iter().map(f64::from).collect(),
            TypedArray::Double(v) => v,
        }
    }

    #[test]
    fn prediction_round_trips_on_integers() {
        let data: Vec<f64> = (0..50).map(|i| (100 + i * i) as f64).collect();
        for precision in [Precision::Bits32, Precision::Bits64] {
            for prediction in [Prediction::Delta, Prediction::Linear] {
                let mut v = widen(truncate_and_predict(&data, precision, 0, prediction).unwrap());
                unpredict(&mut v, precision, prediction);
                assert_eq!(v, data, "{precision:?} {prediction:?}");
            }
        }
    }

    #[test]
    fn truncation_masks_low_mantissa_bits() {
        let v = widen(
            truncate_and_predict(
                &[1.0 + f64::EPSILON],
                Precision::Bits64,
                1,
                Prediction::None,
            )
            .unwrap(),
        );
        assert_eq!(v, [1.0]);
        let v = widen(
            truncate_and_predict(&[2.5, -2.5], Precision::Bits32, -1, Prediction::None).unwrap(),
        );
        assert_eq!(v, [3.0, -3.0]);
        assert!(truncate_and_predict(&[1.0], Precision::Bits32, 32, Prediction::None).is_err());
        assert!(truncate_and_predict(&[1.0], Precision::Bits64, 64, Prediction::None).is_err());
        assert!(truncate_and_predict(&[1.0], Precision::Bits64, 63, Prediction::None).is_ok());
    }
}
