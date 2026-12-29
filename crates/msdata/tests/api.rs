//! Per-array config resolution, CV terms, term parsing and round trips across every mode.

use rawbridge_msdata::numcodec::{
    ArrayKind, ByteOrder, Compression, Config, DecodedArray, Format, Numpress, Precision,
    Prediction, accession as acc, builtin_term_class, config_from_terms, cv_terms, decode, encode,
    encode_integers, mzmlb,
};

fn accs(e: &rawbridge_msdata::numcodec::EncodedArray) -> Vec<&'static str> {
    e.cv_terms.iter().map(|t| t.accession).collect()
}

fn dec(
    e: &rawbridge_msdata::numcodec::EncodedArray,
) -> Result<DecodedArray, rawbridge_msdata::numcodec::Error> {
    decode(&e.data, accs(e), e.config.format, builtin_term_class, None)
}

/// splitmix64, for cheap deterministic property tests.
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 11) as f64 / (1u64 << 53) as f64
    }
}

fn mz(rng: &mut Rng, n: usize) -> Vec<f64> {
    let mut x = 100.0 + rng.unit() * 300.0;
    (0..n)
        .map(|_| {
            let v = x;
            x += rng.unit() * 3.0;
            v
        })
        .collect()
}

fn intensities(rng: &mut Rng, n: usize) -> Vec<f64> {
    (0..n)
        .map(|_| (rng.unit() * 1e6).floor() * if rng.unit() < 0.1 { 0.0 } else { 1.0 })
        .collect()
}

/// msconvert -z --numpressAll: m/z linear+zlib, intensity slof+zlib, other arrays plain zlib.
fn numpress_all_zlib() -> Config {
    let mut c = Config::msconvert_defaults();
    c.compression = Compression::Zlib;
    c.numpress_overrides
        .insert(acc::M_Z_ARRAY.into(), Numpress::Linear);
    c.numpress_overrides
        .insert(acc::TIME_ARRAY.into(), Numpress::Linear);
    c.numpress_overrides
        .insert(acc::INTENSITY_ARRAY.into(), Numpress::Slof);
    c
}

#[test]
fn msconvert_default_terms() {
    let c = Config::msconvert_defaults();
    let e = encode(&[1.0, 2.0], &c, acc::M_Z_ARRAY).unwrap();
    assert_eq!(accs(&e), [acc::FLOAT_64, acc::NO_COMPRESSION]);
    let e = encode(&[1.0, 2.0], &c, acc::INTENSITY_ARRAY).unwrap();
    assert_eq!(accs(&e), [acc::FLOAT_32, acc::NO_COMPRESSION]);
    assert_eq!(e.encoded_length(), 12);
    assert_eq!(e.binary_byte_count, 8);
    let e = encode(&[1.0], &c, "MS:1000786").unwrap();
    assert_eq!(accs(&e), [acc::FLOAT_64, acc::NO_COMPRESSION]);
}

#[test]
fn numpress_zlib_terms_and_round_trip() {
    let mut rng = Rng(7);
    let c = numpress_all_zlib();
    let m = mz(&mut rng, 200);
    let e = encode(&m, &c, acc::M_Z_ARRAY).unwrap();
    assert_eq!(accs(&e), [acc::FLOAT_32, acc::NUMPRESS_LINEAR_ZLIB]);
    assert_eq!(
        e.cv_terms[1].name,
        "MS-Numpress linear prediction compression followed by zlib compression"
    );
    let d = dec(&e).unwrap();
    for (a, b) in m.iter().zip(d.as_f64().unwrap()) {
        assert!((1.0 - a / b).abs() <= 2e-9);
    }

    let i = intensities(&mut rng, 200);
    let e = encode(&i, &c, acc::INTENSITY_ARRAY).unwrap();
    assert_eq!(accs(&e), [acc::FLOAT_32, acc::NUMPRESS_SLOF_ZLIB]);

    // A non-overridden array keeps plain zlib.
    let e = encode(&i, &c, acc::WAVELENGTH_ARRAY).unwrap();
    assert_eq!(accs(&e), [acc::FLOAT_64, acc::ZLIB]);
}

#[test]
fn numpress_without_compression_and_with_zstd() {
    for (compression, linear, pic, slof) in [
        (
            Compression::None,
            acc::NUMPRESS_LINEAR,
            acc::NUMPRESS_PIC,
            acc::NUMPRESS_SLOF,
        ),
        (
            Compression::Zstd,
            acc::NUMPRESS_LINEAR_ZSTD,
            acc::NUMPRESS_PIC_ZSTD,
            acc::NUMPRESS_SLOF_ZSTD,
        ),
    ] {
        let mut rng = Rng(11);
        let i = intensities(&mut rng, 100);
        let m = mz(&mut rng, 100);
        for (n, want, data) in [
            (Numpress::Linear, linear, &m),
            (Numpress::Pic, pic, &i),
            (Numpress::Slof, slof, &i),
        ] {
            let c = Config {
                compression,
                numpress: n,
                ..Config::default()
            };
            let e = encode(data, &c, acc::M_Z_ARRAY).unwrap();
            assert_eq!(accs(&e), [acc::FLOAT_32, want], "{n:?} {compression:?}");
            let d = dec(&e).unwrap();
            assert_eq!(d.len(), data.len());
        }
    }
}

#[test]
fn numpress_falls_back_when_error_exceeds_tolerance() {
    let c = Config {
        numpress: Numpress::Slof,
        compression: Compression::Zlib,
        ..Config::default()
    };
    // Negative intensities cannot be represented by slof.
    let e = encode(&[-5.0, 3.0], &c, acc::INTENSITY_ARRAY).unwrap();
    assert_eq!(e.config.numpress, Numpress::None);
    assert_eq!(accs(&e), [acc::FLOAT_64, acc::ZLIB]);
    let d = dec(&e).unwrap();
    assert_eq!(d.as_f64().unwrap(), &[-5.0, 3.0]);

    // pic: absolute error must stay below 1.
    let c = Config {
        numpress: Numpress::Pic,
        ..Config::default()
    };
    let e = encode(&[1e12], &c, acc::INTENSITY_ARRAY).unwrap();
    assert_eq!(e.config.numpress, Numpress::None);
    let e = encode(&[10.4, 0.0], &c, acc::INTENSITY_ARRAY).unwrap();
    assert_eq!(e.config.numpress, Numpress::Pic);

    // mzMLb: fallback leaves the payload empty for the typed-dataset path.
    let c = Config {
        numpress: Numpress::Slof,
        format: Format::MzMLb,
        ..Config::default()
    };
    let e = encode(&[-5.0, 3.0], &c, acc::INTENSITY_ARRAY).unwrap();
    assert!(e.data.is_empty());
    assert_eq!(e.config.numpress, Numpress::None);
}

#[test]
fn linear_absolute_tolerance() {
    let mut rng = Rng(3);
    let m = mz(&mut rng, 500);
    // msconvert --numpressLinearAbsTol 1e-4 sets the relative tolerance to 0.
    let c = Config {
        numpress: Numpress::Linear,
        numpress_linear_abs_mass_acc: 1e-4,
        numpress_linear_error_tolerance: 0.0,
        ..Config::default()
    };
    let e = encode(&m, &c, acc::M_Z_ARRAY).unwrap();
    assert_eq!(e.config.numpress, Numpress::Linear);
    let fp = rawbridge_msdata::numcodec::numpress::decode_fixed_point(
        &rawbridge_msdata::numcodec::base64::decode(e.text().unwrap().as_bytes()).unwrap(),
    )
    .unwrap();
    assert_eq!(fp, 0.5 / 1e-4);
    let d = dec(&e).unwrap();
    for (a, b) in m.iter().zip(d.as_f64().unwrap()) {
        assert!((a - b).abs() <= 1e-4);
    }
    // Unreachable accuracy: no numpress.
    let c = Config {
        numpress_linear_abs_mass_acc: 1e-15,
        ..c
    };
    let e = encode(&m, &c, acc::M_Z_ARRAY).unwrap();
    assert_eq!(e.config.numpress, Numpress::None);
}

#[test]
fn complex_zstd_and_numpress_are_rejected() {
    let mut c = Config {
        numpress: Numpress::Linear,
        ..Config::default()
    };
    c.compression_overrides
        .insert(acc::M_Z_ARRAY.into(), Compression::ByteShuffleZstd);
    assert!(encode(&[1.0, 2.0], &c, acc::M_Z_ARRAY).is_err());
    assert!(
        config_from_terms(
            [acc::FLOAT_32, acc::DICTIONARY_ZSTD, acc::NUMPRESS_PIC],
            Format::MzML,
            builtin_term_class
        )
        .is_err()
    );
}

#[test]
fn config_from_terms_follows_pwiz() {
    let (c, k) = config_from_terms(
        ["MS:1000514", acc::FLOAT_32, acc::ZLIB],
        Format::MzML,
        builtin_term_class,
    )
    .unwrap();
    assert_eq!(
        (c.precision, c.compression, c.numpress, k),
        (
            Precision::Bits32,
            Compression::Zlib,
            Numpress::None,
            ArrayKind::Float
        )
    );
    // numpress pic with an integer data type is still a float array in mzML
    let (c, k) = config_from_terms(
        [acc::INTEGER_32, acc::NUMPRESS_PIC_ZLIB],
        Format::MzML,
        builtin_term_class,
    )
    .unwrap();
    assert_eq!(
        (c.numpress, c.compression, k),
        (Numpress::Pic, Compression::Zlib, ArrayKind::Float)
    );
    let (c, k) = config_from_terms(
        [acc::INTEGER_64, acc::NO_COMPRESSION],
        Format::MzML,
        builtin_term_class,
    )
    .unwrap();
    assert_eq!((c.precision, k), (Precision::Bits64, ArrayKind::Integer));
    assert!(config_from_terms([acc::ZLIB], Format::MzML, builtin_term_class).is_err());
    let (c, _) = config_from_terms(
        [acc::FLOAT_64, acc::TRUNCATION_DELTA_ZLIB, acc::ZLIB],
        Format::MzML,
        builtin_term_class,
    )
    .unwrap();
    assert_eq!(c.prediction, Prediction::Delta);
}

#[test]
fn integer_arrays() {
    let data: Vec<i64> = vec![0, 1, -1, 1 << 40, i64::MIN, 16_777_217];
    for compression in [
        Compression::None,
        Compression::Zlib,
        Compression::Zstd,
        Compression::ByteShuffleZstd,
        Compression::DictZstd,
    ] {
        let c = Config {
            compression,
            ..Config::default()
        };
        let e = encode_integers(&data, &c, "MS:1000786").unwrap();
        assert_eq!(e.cv_terms[0].accession, acc::INTEGER_64);
        let d = dec(&e).unwrap();
        assert_eq!(d, DecodedArray::Integer(data.clone()));
    }
    // 32-bit goes through float in pwiz: 2^24 + 1 is not representable.
    let c = Config {
        precision: Precision::Bits32,
        ..Config::default()
    };
    let e = encode_integers(&[16_777_217, 5], &c, "MS:1000786").unwrap();
    assert_eq!(accs(&e), [acc::INTEGER_32, acc::NO_COMPRESSION]);
    let d = dec(&e).unwrap();
    assert_eq!(d.as_i64().unwrap(), &[16_777_216, 5]);
}

#[test]
fn every_plain_mode_round_trips() {
    let mut rng = Rng(42);
    for n in [0usize, 1, 2, 3, 17, 1000] {
        let mut data = mz(&mut rng, n);
        if n > 3 {
            data[1] = f64::NAN;
            data[2] = f64::INFINITY;
            data[3] = -0.0;
        }
        for precision in [Precision::Bits32, Precision::Bits64] {
            for byte_order in [ByteOrder::LittleEndian, ByteOrder::BigEndian] {
                for compression in [
                    Compression::None,
                    Compression::Zlib,
                    Compression::Zstd,
                    Compression::ByteShuffleZstd,
                    Compression::DictZstd,
                ] {
                    for format in [Format::MzML, Format::MzMLb] {
                        let complex = matches!(
                            compression,
                            Compression::ByteShuffleZstd | Compression::DictZstd
                        );
                        if complex && format == Format::MzMLb {
                            // pwiz's reader rejects these combinations.
                            continue;
                        }
                        let c = Config {
                            precision,
                            byte_order,
                            compression,
                            format,
                            ..Config::default()
                        };
                        let want: Vec<u64> = data
                            .iter()
                            .map(|&x| match precision {
                                Precision::Bits32 => ((x as f32) as f64).to_bits(),
                                Precision::Bits64 => x.to_bits(),
                            })
                            .collect();
                        // Codec level: every byte order and container.
                        let encoder = rawbridge_msdata::numcodec::Encoder::new(c.clone());
                        let (payload, _, _) = encoder.encode(&data).unwrap();
                        let d = encoder.decode(&payload, Some(n)).unwrap();
                        let got: Vec<u64> = d.iter().map(|x| x.to_bits()).collect();
                        assert_eq!(got, want, "{c:?} n={n}");
                        // Writer level: mzML only, little-endian only.
                        let e = encode(&data, &c, acc::M_Z_ARRAY);
                        if byte_order == ByteOrder::BigEndian {
                            assert!(matches!(
                                e,
                                Err(rawbridge_msdata::numcodec::Error::UnsupportedMode(_))
                            ));
                            continue;
                        }
                        let e = e.unwrap();
                        if format == Format::MzMLb {
                            assert!(e.data.is_empty() && e.binary_byte_count == 0);
                            continue;
                        }
                        let d =
                            decode(&e.data, accs(&e), format, builtin_term_class, Some(n)).unwrap();
                        let got: Vec<u64> =
                            d.as_f64().unwrap().iter().map(|x| x.to_bits()).collect();
                        assert_eq!(got, want, "{c:?} n={n}");
                    }
                }
            }
        }
    }
}

#[test]
fn numpress_property_bounds() {
    let mut rng = Rng(99);
    for _ in 0..50 {
        let n = 1 + (rng.next() % 300) as usize;
        let m = mz(&mut rng, n);
        let i = intensities(&mut rng, n);
        for compression in [Compression::None, Compression::Zlib, Compression::Zstd] {
            let base = Config {
                compression,
                ..Config::default()
            };
            let e = encode(
                &m,
                &Config {
                    numpress: Numpress::Linear,
                    ..base.clone()
                },
                acc::M_Z_ARRAY,
            )
            .unwrap();
            let d = dec(&e).unwrap();
            for (a, b) in m.iter().zip(d.as_f64().unwrap()) {
                assert!((1.0 - a / b).abs() <= 2e-9);
            }
            let e = encode(
                &i,
                &Config {
                    numpress: Numpress::Pic,
                    ..base.clone()
                },
                acc::INTENSITY_ARRAY,
            )
            .unwrap();
            let d = dec(&e).unwrap();
            for (a, b) in i.iter().zip(d.as_f64().unwrap()) {
                assert!((a - b).abs() < 1.0);
            }
            let e = encode(
                &i,
                &Config {
                    numpress: Numpress::Slof,
                    ..base.clone()
                },
                acc::INTENSITY_ARRAY,
            )
            .unwrap();
            let d = dec(&e).unwrap();
            for (a, b) in i.iter().zip(d.as_f64().unwrap()) {
                if *a == 0.0 || *b == 0.0 {
                    assert!((a - b).abs() <= 2e-4);
                } else {
                    assert!((1.0 - a / b).abs() <= 2e-4);
                }
            }
        }
    }
}

#[test]
fn prediction_terms_only_for_mzmlb() {
    let mut c = Config::default();
    c.prediction_overrides
        .insert(acc::M_Z_ARRAY.into(), Prediction::Linear);
    c.truncation_overrides.insert(acc::M_Z_ARRAY.into(), 8);
    let used = c.for_array(acc::M_Z_ARRAY);
    assert_eq!((used.prediction, used.truncation), (Prediction::None, 8));
    assert_eq!(
        cv_terms(&used, ArrayKind::Float)
            .iter()
            .map(|t| t.accession)
            .collect::<Vec<_>>(),
        [acc::FLOAT_64, acc::NO_COMPRESSION]
    );
    c.format = Format::MzMLb;
    let used = c.for_array(acc::M_Z_ARRAY);
    assert_eq!(used.prediction, Prediction::Linear);
    assert_eq!(
        cv_terms(&used, ArrayKind::Float)
            .iter()
            .map(|t| t.accession)
            .collect::<Vec<_>>(),
        [
            acc::FLOAT_64,
            acc::TRUNCATION_LINEAR_ZLIB,
            acc::NO_COMPRESSION
        ]
    );
    let data: Vec<f64> = (0..20).map(|i| 100.0 + i as f64 * 0.25).collect();
    let stored =
        match mzmlb::truncate_and_predict(&data, used.precision, 0, used.prediction).unwrap() {
            mzmlb::TypedArray::Double(v) => v,
            mzmlb::TypedArray::Float(_) => unreachable!(),
        };
    let mut back = stored.clone();
    mzmlb::unpredict(&mut back, used.precision, used.prediction);
    assert_eq!(back, data);
}

#[test]
fn display_matches_pwiz_writeconfig() {
    let c = numpress_all_zlib();
    assert_eq!(
        c.to_string(),
        "\n    m/z: Compression-Numpress-Linear, Compression-Zlib, 64-bit\
         \n    intensity: Compression-Numpress-Slof, Compression-Zlib, 32-bit\
         \n    rt: Compression-Numpress-Linear, Compression-Zlib, 64-bit\
         \nByteOrder_LittleEndian\n"
    );
    let c = Config::msconvert_defaults();
    assert_eq!(
        c.to_string(),
        "\n    m/z: Compression-None, 64-bit\
         \n    intensity: Compression-None, 32-bit\
         \n    rt: Compression-None, 64-bit\
         \nByteOrder_LittleEndian\n"
    );
}

#[test]
fn unknown_encoding_terms_fail_closed() {
    use rawbridge_msdata::numcodec::TermClass;
    // 16-bit float is a binary data type pwiz does not implement.
    let r = config_from_terms(
        ["MS:1000520", acc::NO_COMPRESSION],
        Format::MzML,
        builtin_term_class,
    );
    assert!(
        matches!(r, Err(rawbridge_msdata::numcodec::Error::UnsupportedMode(m)) if m.contains("data type"))
    );
    // A compression child the codec does not know, as classified by a CV.
    let cv = |a: &str| match a {
        "MS:9999999" => TermClass::Compression,
        other => builtin_term_class(other),
    };
    let r = config_from_terms([acc::FLOAT_64, "MS:9999999"], Format::MzML, cv);
    assert!(
        matches!(r, Err(rawbridge_msdata::numcodec::Error::UnsupportedMode(m)) if m.contains("compression type"))
    );
    // Non-encoding terms pass through.
    assert!(
        config_from_terms(
            [acc::FLOAT_64, acc::ZLIB, "MS:1000514", "UO:0000010"],
            Format::MzML,
            cv
        )
        .is_ok()
    );
}

#[test]
fn length_checks_and_decompression_caps() {
    let data: Vec<f64> = (0..100).map(|i| i as f64).collect();
    for compression in [
        Compression::Zlib,
        Compression::Zstd,
        Compression::ByteShuffleZstd,
        Compression::DictZstd,
    ] {
        let c = Config {
            compression,
            ..Config::default()
        };
        let e = encode(&data, &c, acc::M_Z_ARRAY).unwrap();
        let ok = decode(
            &e.data,
            accs(&e),
            Format::MzML,
            builtin_term_class,
            Some(100),
        );
        assert!(ok.is_ok(), "{compression:?}");
        // Claimed length too short: the cap stops decompression (or the length check fires).
        assert!(
            decode(
                &e.data,
                accs(&e),
                Format::MzML,
                builtin_term_class,
                Some(10)
            )
            .is_err()
        );
        assert!(
            decode(
                &e.data,
                accs(&e),
                Format::MzML,
                builtin_term_class,
                Some(101)
            )
            .is_err()
        );
    }
    // A zlib bomb claimed to hold 10 doubles is refused without inflating it.
    let bomb = {
        use std::io::Write;
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        z.write_all(&vec![0u8; 50_000_000]).unwrap();
        rawbridge_msdata::numcodec::base64::encode(&z.finish().unwrap())
    };
    let r = decode(
        bomb.as_bytes(),
        [acc::FLOAT_64, acc::ZLIB],
        Format::MzML,
        builtin_term_class,
        Some(10),
    );
    assert!(matches!(
        r,
        Err(rawbridge_msdata::numcodec::Error::Compression(_))
    ));
    // Bad base64 is an error, not zero bits.
    assert!(
        decode(
            b"AAAA!AAA",
            [acc::FLOAT_32, acc::NO_COMPRESSION],
            Format::MzML,
            builtin_term_class,
            None
        )
        .is_err()
    );
}

/// A stated array length is not trusted with an allocation: a few bytes that claim an enormous
/// array are an error, not a panic or gigabytes of memory.
#[test]
fn huge_stated_length_is_an_error() {
    let mut zlib = Config::msconvert_defaults();
    zlib.compression = Compression::Zlib;
    let c = numpress_all_zlib();
    let mut cases = vec![
        (
            vec![acc::FLOAT_64, acc::ZSTD],
            b"KLUv/SAIQQAAAAAAAAAA+D8=".to_vec(),
        ),
        (
            vec![acc::FLOAT_64, acc::DICTIONARY_ZSTD],
            b"KLUv/SAIQQAAAAAAAAAA+D8=".to_vec(),
        ),
    ];
    for config in [&zlib, &c] {
        let e = encode(&[1.5, 2.5], config, acc::M_Z_ARRAY).unwrap();
        cases.push((accs(&e), e.data));
    }
    for (terms, data) in cases {
        for n in [1 << 60, usize::MAX / 8, usize::MAX] {
            let r = decode(
                &data,
                terms.iter().copied(),
                Format::MzML,
                builtin_term_class,
                Some(n),
            );
            assert!(r.is_err(), "{terms:?} {n}");
        }
    }
    let zstd = decode(
        b"KLUv/SAIQQAAAAAAAAAA+D8=",
        [acc::FLOAT_64, acc::ZSTD],
        Format::MzML,
        builtin_term_class,
        Some(1),
    );
    assert_eq!(zstd.unwrap(), DecodedArray::Float(vec![1.5]));
}
