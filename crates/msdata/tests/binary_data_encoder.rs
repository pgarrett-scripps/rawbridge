// Ported from ProteoWizard pwiz/data/msdata/BinaryDataEncoderTest.cpp at ed8dc8a (Apache-2.0). See NOTICE.

// The sample values are kept verbatim from BinaryDataEncoderTest.cpp.
#![allow(clippy::excessive_precision)]

use rawbridge_msdata::numcodec::{ByteOrder, Compression, Config, Encoder, Numpress, Precision};

const SAMPLE_DATA: [f64; 40] = [
    200.00018816645022000000,
    0.00000000000000000000,
    200.00043034083151000000,
    0.00000000000000000000,
    200.00067251579924000000,
    0.00000000000000000000,
    200.00091469135347000000,
    0.00000000000000000000,
    201.10647068550810000000,
    0.00000000000000000000,
    201.10671554643099000000,
    0.00000000000000000000,
    201.10696040795017000000,
    0.00000000000000000000,
    201.10720527006566000000,
    0.00000000000000000000,
    201.10745013277739000000,
    908.68475341796875000000,
    201.10769499608537000000,
    1266.26928710937500000000,
    201.10793985998967000000,
    1258.11450195312500000000,
    201.10818472449023000000,
    848.79339599609375000000,
    201.10842958958708000000,
    0.00000000000000000000,
    201.10867445528024000000,
    0.00000000000000000000,
    201.10891932156963000000,
    0.0000000000000000000,
    200.0,
    0.0,
    300.0,
    1.0,
    400.0,
    10.0,
    500.0,
    100.0,
    600.0,
    1000.0,
];

// regression test strings
const SAMPLE_ENCODED_32_BIG: &str = "Q0gADAAAAABDSAAcAAAAAENIACwAAAAAQ0gAPAAAAABDSRtCAAAAAENJG1IAAAAAQ0kbYgAAAABDSRtyAAAAAENJG4JEYyvTQ0kbkkSeSJ5DSRuiRJ1DqkNJG7JEVDLHQ0kbwgAAAABDSRvSAAAAAENJG+IAAAAAQ0gAAAAAAABDlgAAP4AAAEPIAABBIAAAQ/oAAELIAABEFgAARHoAAA==";
const SAMPLE_ENCODED_32_LITTLE: &str = "DABIQwAAAAAcAEhDAAAAACwASEMAAAAAPABIQwAAAABCG0lDAAAAAFIbSUMAAAAAYhtJQwAAAAByG0lDAAAAAIIbSUPTK2NEkhtJQ55InkSiG0lDqkOdRLIbSUPHMlREwhtJQwAAAADSG0lDAAAAAOIbSUMAAAAAAABIQwAAAAAAAJZDAACAPwAAyEMAACBBAAD6QwAAyEIAABZEAAB6RA==";
const SAMPLE_ENCODED_64_LITTLE: &str = "/xedigEAaUAAAAAAAAAAAIV5fYYDAGlAAAAAAAAAAACkK16CBQBpQAAAAAAAAAAAXy4/fgcAaUAAAAAAAAAAAK4HNjVoI2lAAAAAAAAAAACrvLg2aiNpQAAAAAAAAAAAnMM7OGwjaUAAAAAAAAAAAIIcvzluI2lAAAAAAAAAAABax0I7cCNpQAAAAGB6ZYxAJcTGPHIjaUAAAADAE8mTQOUSSz50I2lAAAAAQHWok0CYs88/diNpQAAAAOBYhopAP6ZUQXgjaUAAAAAAAAAAANvq2UJ6I2lAAAAAAAAAAABpgV9EfCNpQAAAAAAAAAAAAAAAAAAAaUAAAAAAAAAAAAAAAAAAwHJAAAAAAAAA8D8AAAAAAAB5QAAAAAAAACRAAAAAAABAf0AAAAAAAABZQAAAAAAAwIJAAAAAAABAj0A=";
const SAMPLE_ENCODED_64_BIG: &str = "QGkAAYqdF/8AAAAAAAAAAEBpAAOGfXmFAAAAAAAAAABAaQAFgl4rpAAAAAAAAAAAQGkAB34/Ll8AAAAAAAAAAEBpI2g1NgeuAAAAAAAAAABAaSNqNri8qwAAAAAAAAAAQGkjbDg7w5wAAAAAAAAAAEBpI245vxyCAAAAAAAAAABAaSNwO0LHWkCMZXpgAAAAQGkjcjzGxCVAk8kTwAAAAEBpI3Q+SxLlQJOodUAAAABAaSN2P8+zmECKhljgAAAAQGkjeEFUpj8AAAAAAAAAAEBpI3pC2erbAAAAAAAAAABAaSN8RF+BaQAAAAAAAAAAQGkAAAAAAAAAAAAAAAAAAEBywAAAAAAAP/AAAAAAAABAeQAAAAAAAEAkAAAAAAAAQH9AAAAAAABAWQAAAAAAAECCwAAAAAAAQI9AAAAAAAA=";
const SAMPLE_ENCODED_32_LITTLE_ZLIB: &str = "eJzjYfBwZgACGSitA6VtoLSTtCeYDoLSSVC6CEo3AenL2skuk4D0PI95LouA9CrnuS6bgPRxoxCXQ1B1l6D0IyjNADWfgWEakG6wZ2A4AaQVHBkYfgHpE04MDGIuDAxVLgB7LB3q";
const SAMPLE_ENCODED_32_BIG_ZLIB: &str = "eJxz9mDgYQACZw8GGSitA6VtwLSntBOUDoLSSVC6CEo3uSRrXwbSk1zmecwD0otc5jqvAtKbXEKMjgPpQ1B1l6D0I6j5YOA8jYHBvgFIn2BgcFQA0r8YGJyAbBcxIK5iYAAAfLkd6g==";
const SAMPLE_ENCODED_64_LITTLE_ZLIB: &str = "eJz7Lz63i5Eh04EBClora9uYkfhLtOOaWJH48Xr2dexI/HXsZqYZygj+6j07zLKQ+HMOW1vkIPGbZPZb5iHxo447WRdA+AlVqT0OqkeO2RRB+AeET052eCrkbVcC4TuUrpjsMGPzefsyCP9BRFuXg/2yEMcKJPNuv7rpVIXEz2yMd6lB4kNFUfkHiqD8D/YQuhLKV4HQDvVQfiSEPtAEFe93AACmsz1+";
const SAMPLE_ENCODED_64_BIG_ZLIB: &str = "eJxzyGRg7Jor/p8BChwyGZjbaitbkfisTXHaS5D47HX2evEIvnKGqRn7OiR+ltmOPauR+DkW1ofnIPHzLPfLNCHxC6ydjkc59KRWJUD4RTbHjqg6TD4pfADCL7HzFnrqMHlFqQOEX2Z/fvMMh662iAcQfoVjyDJ7JPOqnG6+uo3Er3GJb8xEcj8KcCg6AKbtP0D5lVBaBUrXO0DoSCi/CaLeoR8iDgC0Qj1+";
const SAMPLE_ENCODED_NUMPRESS_LINEAR: &str = "QS69PAAAAAAu7AEMAAAAAA9J0wgQ61LPfgY70wgQbTLPfg4d0wgQ7hLPfgMM1BgQwGKtfgvq1SgQ4UKtfgjc1SgQIyKtfgXO1SgQRAKtfgKw5SgQ78OG4QNVqQugf3Tmpg+6yRCARe2G9wiYdBGAecaFZgs+qjKwizv8oQVa5SgQS0GtfgJM5SgQjCGtfgwC5BgQApLPfgicxA4Q5MmQzQzK9+kgoDYaDQAvNdQwS+AZrAhzqAY5hKD/kA==";
const SAMPLE_ENCODED_NUMPRESS_LINEAR_ZLIB: &str = "eJxz1NtrwwAEem8YeUA0v+dlDoHXQefr2KyBjFyj83V8skDGO6Hzdcw8VyQEDiStreN+dVVD4KHT2jqOO0CGstLaOtZzQIYL09o6pg1PNQTeH257yBy6kntBfcmzZfy7Tgo0uL5t+84xo0SwofJYaxq33SqjDd3WfxayRgEVezsCdfkAGT2Ka+t4mJ5ICDBNOl/HMecIn8CTkxPO8pz6/lJhgZkUL4O+6RUD7weSaziKV7BZtiz4PwEAkp1KXg==";
const SAMPLE_ENCODED_NUMPRESS_SLOF: &str = "QMHqAAAAAAACvgAAAr4AAAK+AAACvgAANL4AADS+AAA0vgAANL4AADS+GvQ0vvr/NL6//zS+qfE0vgAANL4AADS+AAACvgAAeszWGMHW6VW73lqlQOWH9w==";
const SAMPLE_ENCODED_NUMPRESS_SLOF_ZLIB: &str =
    "eJxzOPiKAQSY9qFiEwws9cVk36//Jvv2A/HKj8hyIPVVZ65JHLz2MnT3vailDk/bvwMAn1ogtQ==";
const SAMPLE_ENCODED_NUMPRESS_PIC: &str =
    "aMhoyGjIaMhpyGnIachpyGnF2DacUvRpxa5GnFFTachpyGnIaMhcIXFQkXpU8WRlhSWOMA==";
const SAMPLE_ENCODED_NUMPRESS_PIC_ZLIB: &str =
    "eJzLOJEBhpkwePSG2ZygL5lH17nNCQyGiGWciFEsDJhYFfIxJbVVtc8AAAjsG4c=";
const SAMPLE_ENCODED_MODIFIED_64_BIG_ZLIB: &str = "eJxzyGRg7Jor/r/+/X8wcMhkYG6rrWz9j+CzNsVpL6m/D+ez19nrxf+H85UzTM3Y1zFAAZCfZbZjz2okfo6F9eE5SPw8y/0yTUj8Amun41EOPalVCRB+kc2xI6oOk08KH4DwS+y8hZ46TF5R6gDhl9mf3zzDoast4gGEX+EYssweybwqp5uvbiPxa1ziGzMRfAYU4FB0AEzbf4DyK6G0CpSud4DQkVB+E0S9Qz9EHACREFv+";

const SAMPLE_ENCODED_32_ZSTD: &str = "KLUv/SCghQMAVAUMAEhDAAAAABwsPEIbSVJicoIbSUPTK2NEkhtJQ55InkSiG0lDqkOdRLIbSUPHMlREwtLiAAAAlkMAAIA/AADIQwAAIEEAAPpDAADIQgAAFkQAAHpECwBzyALyQWYZQiYgC8gHkoHmgBPg7txyBA==";
const SAMPLE_ENCODED_64_ZSTD: &str = "KLUv/WBAAJ0FAMQH/xedigEAaUAAhXl9hgOkK16CBV8uP34Hrgc2NWgjq7y4Nmqcwzs4bIIcvzluWsdCO3BgemWMQCXExjxywBPJk0DlEks+dEB1qJNAmLPPP3bgWIaKQD+mVEF42+rZQnppgV9EfMBy8D8AeUAAJEBAf0AAAFlAwIJAAECPQBoAIAY4AmyANoAMlYunSgQtAASAARg9MabgBjAQGAgMBAYCQwOjgdHAaLALMBoYPdPoDBwB";
const SAMPLE_ENCODED_32_SHUFFLE_ZSTD: &str = "KLUv/SCg/QIAVAQMABwALAA8AEIAUgBiAHIAgtOSnqKqssfCANIA4gAbKxtIG0MbMkhJY0meSZ1JVEgAloDIIPrIFnpDAEQAQz9DQUNCREQKAGAAyG6up5jDALlcZqW2nTksR1w94AQ=";
const SAMPLE_ENCODED_64_SHUFFLE_ZSTD: &str = "KLUv/WBAAD0GADIMKjIwc9IawKBH6X442Jy+dOTi9k0fskbmRtDHm1FJn/8+YigSr2eHAr2kZTwCsMpwNCmdAnd3d9g9lazC5AAldFo1VmO1lO1a761VF8y1c2VcR6aKUISAfBCcUh47ctyoUVRgQIARSyF+sHtoOWCQNmQ4urBkVnXVtOdEnhJzltokpTmKvUiy5cmgL2cOxKnT4M2aogoTohZsfWJXAkVoMcsypkxTlyiHAgwAgADIbq6jm4TJ9TRzWI64Au8E2wm2E2znBpw=";
const SAMPLE_ENCODED_32_DICT_ZSTD: &str = "KLUv/SCspQMAtAWEAB0ADBwsPEJSYnKCkqKywtLix9MAqp4bMisAQ0gAgCDISEmWyPoWVGN6nZ4AP0FCQ0QFAAYABwAIAAkACgALAAwADRkOHA8bEBgRABIAEwAEABQBFQIWAxcaCgBAEIBXsBdnWNMCbt+iSuMZKjBtAG0=";
const SAMPLE_ENCODED_64_DICT_ZSTD: &str = "KLUv/WAgAPUFAAQK+AAdAP+FpF+uq5yCWiXlmD/baQAXeSsuB7zDHMfEErOm6oEAnX1ePza4O79CxkvPVNlfAIqGgn41Njg5Ozw+P0FCROBgAEDAAAEDBQdoamxucHJ0dnh6fFh6AHUTI8AAQMCGZUCoyQDwJFlpcnl/goqMj5OTAD9ABQAGAAcACAAJAAoACwAMAA0ZDhwPGxAYEQASABMABAAUARUCFgMXGgwAwE5AV3xfIpR2MxZLaD6DChwAOABwADBtAG0=";

fn regression_test(config: &Config, expect_numpress_ignored: bool) -> &'static str {
    use ByteOrder::*;
    use Compression as C;
    use Precision::*;
    if expect_numpress_ignored {
        return SAMPLE_ENCODED_MODIFIED_64_BIG_ZLIB;
    }
    let zlib = config.compression == C::Zlib;
    match config.numpress {
        Numpress::Linear if zlib => return SAMPLE_ENCODED_NUMPRESS_LINEAR_ZLIB,
        Numpress::Linear => return SAMPLE_ENCODED_NUMPRESS_LINEAR,
        Numpress::Pic if zlib => return SAMPLE_ENCODED_NUMPRESS_PIC_ZLIB,
        Numpress::Pic => return SAMPLE_ENCODED_NUMPRESS_PIC,
        Numpress::Slof if zlib => return SAMPLE_ENCODED_NUMPRESS_SLOF_ZLIB,
        Numpress::Slof => return SAMPLE_ENCODED_NUMPRESS_SLOF,
        Numpress::None => {}
    }
    match (config.precision, config.byte_order, config.compression) {
        (Bits32, LittleEndian, C::None) => SAMPLE_ENCODED_32_LITTLE,
        (Bits32, BigEndian, C::None) => SAMPLE_ENCODED_32_BIG,
        (Bits64, LittleEndian, C::None) => SAMPLE_ENCODED_64_LITTLE,
        (Bits64, BigEndian, C::None) => SAMPLE_ENCODED_64_BIG,
        (Bits32, LittleEndian, C::Zlib) => SAMPLE_ENCODED_32_LITTLE_ZLIB,
        (Bits32, BigEndian, C::Zlib) => SAMPLE_ENCODED_32_BIG_ZLIB,
        (Bits64, LittleEndian, C::Zlib) => SAMPLE_ENCODED_64_LITTLE_ZLIB,
        (Bits64, BigEndian, C::Zlib) => SAMPLE_ENCODED_64_BIG_ZLIB,
        (Bits64, _, C::Zstd) => SAMPLE_ENCODED_64_ZSTD,
        (Bits32, _, C::Zstd) => SAMPLE_ENCODED_32_ZSTD,
        (Bits64, _, C::ByteShuffleZstd) => SAMPLE_ENCODED_64_SHUFFLE_ZSTD,
        (Bits32, _, C::ByteShuffleZstd) => SAMPLE_ENCODED_32_SHUFFLE_ZSTD,
        (Bits64, _, C::DictZstd) => SAMPLE_ENCODED_64_DICT_ZSTD,
        (Bits32, _, C::DictZstd) => SAMPLE_ENCODED_32_DICT_ZSTD,
        (_, _, c) => panic!("no sample encoding for compression {c:?}"),
    }
}

fn bits(v: &[f64]) -> Vec<u64> {
    v.iter().map(|d| d.to_bits()).collect()
}

/// pwiz's `testConfiguration`. Encodings must equal pwiz's strings exactly, except that a
/// compressed stream may differ in bytes (zlib/zstd identity is not required) as long as it
/// decodes to exactly the same values as pwiz's stream. Returns whether bytes matched.
fn test_configuration(config: &Config) -> bool {
    let mut binary = SAMPLE_DATA.to_vec();
    let binary_int: Vec<i64> = SAMPLE_DATA.iter().map(|&d| d as i64).collect();

    let check_numpress_max_error_suppression =
        config.numpress != Numpress::None && config.numpress_linear_error_tolerance > 0.0;
    if check_numpress_max_error_suppression {
        // attempt to blow out the numpress lossiness limiter
        binary[1] = f64::MAX - 0.1;
        binary[3] = -binary[1];
        binary[5] = 0.5 * binary[1];
        binary[7] = 0.5 * binary[3];
    }

    let encoder = Encoder::new(config.clone());
    let (encoded, _, used) = encoder.encode(&binary).unwrap();
    let encoded = String::from_utf8(encoded).unwrap();
    let expected = regression_test(config, check_numpress_max_error_suppression);
    if check_numpress_max_error_suppression {
        assert_eq!(used.numpress, Numpress::None, "numpress must fall back");
    }
    let decoder = Encoder::new(used.clone());

    let identical = encoded == expected;
    if !identical {
        eprintln!(
            "compressed bytes differ from pwiz (values identical): {:?} {:?} {:?} {:?}",
            used.precision, used.byte_order, used.compression, config.numpress
        );
        assert_ne!(
            used.compression,
            Compression::None,
            "uncompressed encoding differs from pwiz for {config:?}"
        );
        let ours = decoder
            .decode(encoded.as_bytes(), Some(binary.len()))
            .unwrap();
        let theirs = decoder
            .decode(expected.as_bytes(), Some(binary.len()))
            .unwrap();
        assert_eq!(
            bits(&ours),
            bits(&theirs),
            "decoded values differ for {config:?}"
        );
    }

    let (encoded_int, _, _) = encoder.encode_integers(&binary_int).unwrap();
    let decoded = decoder
        .decode(encoded.as_bytes(), Some(binary.len()))
        .unwrap();
    let decoded_int = decoder
        .decode_integers(&encoded_int, Some(binary_int.len()))
        .unwrap();
    assert_eq!(binary.len(), decoded.len());
    assert_eq!(binary_int.len(), decoded_int.len());
    assert_eq!(binary_int, decoded_int);

    let epsilon = if config.precision == Precision::Bits64 {
        1e-14
    } else {
        1e-5
    };
    match config.numpress {
        Numpress::Linear | Numpress::Slof | Numpress::Pic => {
            for (&it, &jt) in binary.iter().zip(&decoded) {
                if it == 0.0 || jt == 0.0 {
                    assert!((it - jt).abs() <= 0.1, "{it} vs {jt}");
                } else if it > jt {
                    assert!(jt / it > 0.999, "{it} vs {jt}");
                } else {
                    assert!(it / jt > 0.999, "{it} vs {jt}");
                }
            }
        }
        Numpress::None => {
            for (&it, &jt) in binary.iter().zip(&decoded) {
                assert!((it - jt).abs() <= epsilon, "{it} vs {jt}");
            }
        }
    }
    identical
}

fn cfg(precision: Precision, byte_order: ByteOrder, compression: Compression) -> Config {
    Config {
        precision,
        byte_order,
        compression,
        ..Config::default()
    }
}

#[test]
fn uncompressed_encodings_match_pwiz_exactly() {
    use ByteOrder::*;
    use Precision::*;
    for (p, b) in [
        (Bits32, LittleEndian),
        (Bits32, BigEndian),
        (Bits64, LittleEndian),
        (Bits64, BigEndian),
    ] {
        assert!(test_configuration(&cfg(p, b, Compression::None)));
    }
}

#[test]
fn zlib_encodings_decode_like_pwiz() {
    use ByteOrder::*;
    use Precision::*;
    for (p, b) in [
        (Bits32, LittleEndian),
        (Bits32, BigEndian),
        (Bits64, LittleEndian),
        (Bits64, BigEndian),
    ] {
        test_configuration(&cfg(p, b, Compression::Zlib));
    }
}

#[test]
fn zstd_encodings_decode_like_pwiz() {
    use Precision::*;
    for c in [
        Compression::Zstd,
        Compression::ByteShuffleZstd,
        Compression::DictZstd,
    ] {
        for p in [Bits64, Bits32] {
            test_configuration(&cfg(p, ByteOrder::LittleEndian, c));
        }
    }
}

/// The numpress block of pwiz's `test()`: with and without zlib, then with tolerances that
/// force the fallback.
#[test]
fn numpress_sequence_from_pwiz() {
    let mut config = Config {
        byte_order: ByteOrder::BigEndian,
        compression: Compression::None,
        precision: Precision::Bits64,
        numpress_linear_error_tolerance: 0.0,
        numpress_slof_error_tolerance: 0.0,
        ..Config::default()
    };
    let mut zloop = 3;
    while zloop > 0 {
        zloop -= 1;
        for n in [Numpress::Linear, Numpress::Slof, Numpress::Pic] {
            config.numpress = n;
            let identical = test_configuration(&config);
            if config.compression == Compression::None {
                assert!(identical, "{n:?} without zlib must match pwiz exactly");
            }
        }
        config.compression = Compression::Zlib;
        if zloop == 1 {
            config.numpress_linear_error_tolerance = 0.01;
            config.numpress_slof_error_tolerance = 0.01;
        }
    }
}

/// pwiz's `testBadFile` with BinaryDataEncoderTest.bad.bin: 32-bit little-endian zlib once
/// failed to flush; every value must survive exactly.
#[test]
fn bad_file_round_trips() {
    let raw = include_bytes!("data/BinaryDataEncoderTest.bad.bin");
    assert_eq!(raw.len() % 8, 0);
    let data: Vec<f64> = raw
        .as_chunks::<8>()
        .0
        .iter()
        .map(|&c| f64::from_le_bytes(c))
        .collect();
    let config = cfg(
        Precision::Bits32,
        ByteOrder::LittleEndian,
        Compression::Zlib,
    );
    let encoder = Encoder::new(config);
    let (encoded, _, _) = encoder.encode(&data).unwrap();
    let decoded = encoder.decode(&encoded, Some(data.len())).unwrap();
    assert_eq!(decoded.len(), data.len());
    for (d, x) in decoded.iter().zip(&data) {
        assert_eq!(d, x);
    }
}

/// Every zstd payload in the fixtures (pwiz's six from BinaryDataEncoderTest.cpp) decodes with
/// ruzstd to exactly the bytes libzstd gives, and to the sample values.
#[cfg(feature = "zstd-encode")]
#[test]
fn ruzstd_decodes_every_pwiz_zstd_payload_like_libzstd() {
    use Precision::*;
    for c in [
        Compression::Zstd,
        Compression::ByteShuffleZstd,
        Compression::DictZstd,
    ] {
        for p in [Bits64, Bits32] {
            let config = cfg(p, ByteOrder::LittleEndian, c);
            let payload = regression_test(&config, false);
            let raw = rawbridge_msdata::numcodec::base64::decode(payload.as_bytes()).unwrap();
            let ruzstd = rawbridge_msdata::numcodec::mzd::decompress(&raw, None).unwrap();
            let libzstd = zstd::stream::decode_all(&raw[..]).unwrap();
            assert_eq!(ruzstd, libzstd, "{p:?} {c:?}");
            let values = Encoder::new(config.clone())
                .decode(payload.as_bytes(), Some(SAMPLE_DATA.len()))
                .unwrap();
            let expected: Vec<f64> = match p {
                Bits64 => SAMPLE_DATA.to_vec(),
                Bits32 => SAMPLE_DATA.iter().map(|&d| d as f32 as f64).collect(),
            };
            assert_eq!(bits(&values), bits(&expected), "{p:?} {c:?}");
        }
    }
}

/// Random arrays compressed by libzstd (several levels, several frames, skippable frames, and
/// pwiz's byte-shuffle and dictionary layouts) decode with ruzstd to exactly the input.
#[cfg(feature = "zstd-encode")]
#[test]
fn ruzstd_decodes_libzstd_round_trips_exactly() {
    use rawbridge_msdata::numcodec::mzd;
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for (case, n) in [0usize, 1, 7, 100, 4096, 65_537, 300_000]
        .into_iter()
        .enumerate()
    {
        // Mass-spectrum-like doubles: sorted m/z with repeats and zero intensities.
        let mut values = Vec::with_capacity(n);
        let mut mz = 100.0f64;
        for i in 0..n {
            let r = next();
            mz += (r % 1000) as f64 * 1e-4;
            values.push(match (case + i) % 3 {
                0 => mz,
                1 => 0.0,
                _ => f64::from_bits(r),
            });
        }
        let bytes: Vec<u8> = values.iter().flat_map(|v| v.to_le_bytes()).collect();
        for level in [1, 3, 19] {
            let c = zstd::bulk::compress(&bytes, level).unwrap();
            assert_eq!(
                mzd::decompress(&c, None).unwrap(),
                bytes,
                "n={n} level={level}"
            );
            assert_eq!(
                mzd::decompress(&c, Some(bytes.len())).unwrap(),
                bytes,
                "n={n} level={level} limit"
            );
        }
        // Streaming encoder (no content size in the header), two frames, a skippable frame.
        let mut streamed = zstd::stream::encode_all(&bytes[..], 3).unwrap();
        streamed.extend_from_slice(&[0x50, 0x2A, 0x4D, 0x18, 3, 0, 0, 0, 1, 2, 3]);
        streamed.extend(zstd::bulk::compress(&bytes, 3).unwrap());
        let both = [bytes.clone(), bytes.clone()].concat();
        assert_eq!(
            mzd::decompress(&streamed, None).unwrap(),
            both,
            "n={n} frames"
        );
        assert_eq!(zstd::stream::decode_all(&streamed[..]).unwrap(), both);
        if n > 0 {
            assert!(
                mzd::decompress(&streamed, Some(both.len() - 1)).is_err(),
                "n={n} limit must hold"
            );
        }
        for width in [4, 8] {
            let b = &bytes[..bytes.len() / width * width];
            let s = mzd::byteshuffle_compress(b, width).unwrap();
            assert_eq!(mzd::byteshuffle_decompress(&s, width, None).unwrap(), b);
            let d = mzd::dict_compress(b, width).unwrap();
            assert_eq!(mzd::dict_decompress(&d, width, None).unwrap(), b);
        }
    }
}

/// Arrays compressed one after another on a thread, long and short and empty, have the bytes each has
/// as the first one on a new thread, which makes its own zlib encoder.
#[test]
fn zlib_arrays_do_not_depend_on_those_before() {
    let config = Config {
        compression: Compression::Zlib,
        ..Config::default()
    };
    // xorshift: values with and without repeats
    let mut x = 88_172_645_463_325_252_u64;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        x
    };
    for length in [40, 0, 90_000, 3, 1, 5_000, 40, 40, 200_000, 7] {
        let modulus = if length % 3 == 0 { 50 } else { u64::MAX };
        let data: Vec<f64> = (0..length).map(|_| (next() % modulus) as f64).collect();
        let encoder = Encoder::new(config.clone());
        let here = encoder.encode(&data).unwrap().0;
        let first = std::thread::spawn(move || encoder.encode(&data).unwrap().0);
        assert!(here == first.join().unwrap(), "{length} values");
    }
}
