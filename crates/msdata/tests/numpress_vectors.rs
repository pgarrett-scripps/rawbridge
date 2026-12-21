//! Bit-exact comparison with pwiz's MSNumpress.cpp.
//!
//! tests/data/numpress_vectors.txt was produced by compiling pwiz's own
//! pwiz/data/msdata/MSNumpress.cpp (ed8dc8a, Apache-2.0) with tests/oracle/numpress_oracle.cpp.

use rawbridge_msdata::numcodec::numpress;

fn parse_doubles(s: &str) -> Vec<f64> {
    if s == "-" {
        return Vec::new();
    }
    s.split(',')
        .map(|h| f64::from_bits(u64::from_str_radix(h, 16).unwrap()))
        .collect()
}

fn parse_bytes(s: &str) -> Vec<u8> {
    if s == "-" {
        return Vec::new();
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

fn bits(v: &[f64]) -> Vec<u64> {
    v.iter().map(|d| d.to_bits()).collect()
}

#[test]
fn matches_pwiz_msnumpress() {
    let text = include_str!("data/numpress_vectors.txt");
    let mut counts = [0usize; 4];
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let f: Vec<&str> = line.split(' ').collect();
        assert_eq!(f.len(), 6, "bad line {line}");
        let (kind, name) = (f[0], f[1]);
        let fp = if f[2] == "-" {
            0.0
        } else {
            f64::from_bits(u64::from_str_radix(f[2], 16).unwrap())
        };
        let data = parse_doubles(f[3]);
        match kind {
            "linear" => {
                let enc = numpress::encode_linear(&data, fp);
                assert_eq!(enc, parse_bytes(f[4]), "linear encode {name}");
                if enc.len() >= 12 {
                    let dec = numpress::decode_linear(&enc).unwrap();
                    assert_eq!(
                        bits(&dec),
                        bits(&parse_doubles(f[5])),
                        "linear decode {name}"
                    );
                }
                counts[0] += 1;
            }
            "pic" => {
                let enc = numpress::encode_pic(&data);
                assert_eq!(enc, parse_bytes(f[4]), "pic encode {name}");
                let dec = numpress::decode_pic(&enc).unwrap();
                assert_eq!(bits(&dec), bits(&parse_doubles(f[5])), "pic decode {name}");
                counts[1] += 1;
            }
            "slof" => {
                let enc = numpress::encode_slof(&data, fp);
                assert_eq!(enc, parse_bytes(f[4]), "slof encode {name}");
                let dec = numpress::decode_slof(&enc).unwrap();
                assert_slof_decode(&dec, &parse_doubles(f[5]), name);
                counts[2] += 1;
            }
            "optimal" => {
                let want = parse_doubles(f[4]);
                let got = [
                    numpress::optimal_linear_fixed_point(&data),
                    numpress::optimal_slof_fixed_point(&data),
                    numpress::optimal_linear_fixed_point_mass(&data, 1e-4),
                    numpress::optimal_linear_fixed_point_mass(&data, 1e-12),
                ];
                assert_eq!(bits(&got), bits(&want), "optimal fixed points {name}");
                counts[3] += 1;
            }
            other => panic!("unknown kind {other}"),
        }
    }
    assert!(counts.iter().all(|&c| c > 0), "{counts:?}");
}

/// SLOF decode is `exp(x) - 1`. The vectors match glibc's `exp()`; Apple's libm and the
/// Windows CRT can round `exp()` one ULP differently, so other targets allow one ULP of the
/// `exp()` result (up to two ULP after subtracting 1). On Linux the bits must match.
fn assert_slof_decode(got: &[f64], want: &[f64], name: &str) {
    if cfg!(target_os = "linux") {
        assert_eq!(bits(got), bits(want), "slof decode {name}");
        return;
    }
    assert_eq!(got.len(), want.len(), "slof decode {name}: length");
    for (i, (g, w)) in got.iter().zip(want).enumerate() {
        let tol = f64::EPSILON * (w.abs() + 1.0);
        assert!((g - w).abs() <= tol, "slof decode {name}[{i}]: {g} vs {w}");
    }
}
