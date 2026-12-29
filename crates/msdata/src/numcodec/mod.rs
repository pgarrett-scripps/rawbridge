// Ported from ProteoWizard pwiz/data/msdata/BinaryDataEncoder.cpp/.hpp at ed8dc8a (Apache-2.0),
// with the per-array config resolution, CV-term selection and term parsing from
// pwiz/data/msdata/IO.cpp (writeBinaryDataArray, HandlerBinaryDataArray::getConfig). See NOTICE.

//! Binary data array encoding shared by the mzML, mzMLb and mzXML writers and readers.
//!
//! This is pwiz's `BinaryDataEncoder`: 32/64-bit precision with per-array overrides, byte
//! order, zlib and Zstandard compression (plain, byte-shuffled, dictionary), MS-Numpress with
//! pwiz's error-tolerance fallback, and base64. Array types and CV terms are PSI-MS accession
//! strings (see [`accession`]), so the crate does not depend on the CV or model crates.
//!
//! Typical use:
//!
//! ```
//! use rawbridge_msdata::numcodec::{accession, builtin_term_class, decode, encode, Compression, Config, Format};
//!
//! let config = Config { compression: Compression::Zlib, ..Config::default() };
//! let mz = [100.0, 200.5, 300.25];
//! let encoded = encode(&mz, &config, accession::M_Z_ARRAY).unwrap();
//! let terms: Vec<&str> = encoded.cv_terms.iter().map(|t| t.accession).collect();
//! assert_eq!(terms, ["MS:1000523", "MS:1000574"]);
//! // Readers pass a CV-backed classifier; builtin_term_class knows only this crate's terms.
//! let decoded = decode(&encoded.data, terms, Format::MzML, builtin_term_class, Some(3)).unwrap();
//! assert_eq!(decoded.as_f64().unwrap(), &mz);
//! ```

pub mod base64;
pub mod mzd;
pub mod mzmlb;
pub mod numpress;

use std::collections::BTreeMap;
use std::fmt;
use std::io::{Read, Write};

/// PSI-MS accessions used by binary data arrays.
pub mod accession {
    /// m/z array
    pub const M_Z_ARRAY: &str = "MS:1000514";
    /// intensity array
    pub const INTENSITY_ARRAY: &str = "MS:1000515";
    /// time array
    pub const TIME_ARRAY: &str = "MS:1000595";
    /// wavelength array
    pub const WAVELENGTH_ARRAY: &str = "MS:1000617";
    /// ion mobility array
    pub const ION_MOBILITY_ARRAY: &str = "MS:1002893";
    /// raw ion mobility drift time array
    pub const RAW_ION_MOBILITY_DRIFT_TIME_ARRAY: &str = "MS:1003153";
    /// mean inverse reduced ion mobility array
    pub const MEAN_INVERSE_REDUCED_ION_MOBILITY_ARRAY: &str = "MS:1003006";
    /// mean ion mobility drift time array
    pub const MEAN_ION_MOBILITY_DRIFT_TIME_ARRAY: &str = "MS:1002477";
    /// deconvoluted ion mobility drift time array
    pub const DECONVOLUTED_ION_MOBILITY_DRIFT_TIME_ARRAY: &str = "MS:1003156";

    /// 32-bit integer
    pub const INTEGER_32: &str = "MS:1000519";
    /// 32-bit float
    pub const FLOAT_32: &str = "MS:1000521";
    /// 64-bit integer
    pub const INTEGER_64: &str = "MS:1000522";
    /// 64-bit float
    pub const FLOAT_64: &str = "MS:1000523";

    /// no compression
    pub const NO_COMPRESSION: &str = "MS:1000576";
    /// zlib compression
    pub const ZLIB: &str = "MS:1000574";
    /// zstd compression
    pub const ZSTD: &str = "MS:1003780";
    /// byte-shuffled zstd compression
    pub const BYTE_SHUFFLED_ZSTD: &str = "MS:1003781";
    /// dictionary-encoded zstd compression
    pub const DICTIONARY_ZSTD: &str = "MS:1003782";
    /// MS-Numpress linear prediction compression
    pub const NUMPRESS_LINEAR: &str = "MS:1002312";
    /// MS-Numpress positive integer compression
    pub const NUMPRESS_PIC: &str = "MS:1002313";
    /// MS-Numpress short logged float compression
    pub const NUMPRESS_SLOF: &str = "MS:1002314";
    /// MS-Numpress linear prediction compression followed by zlib compression
    pub const NUMPRESS_LINEAR_ZLIB: &str = "MS:1002746";
    /// MS-Numpress positive integer compression followed by zlib compression
    pub const NUMPRESS_PIC_ZLIB: &str = "MS:1002747";
    /// MS-Numpress short logged float compression followed by zlib compression
    pub const NUMPRESS_SLOF_ZLIB: &str = "MS:1002748";
    /// MS-Numpress linear prediction compression followed by zstd compression
    pub const NUMPRESS_LINEAR_ZSTD: &str = "MS:1003783";
    /// MS-Numpress positive integer compression followed by zstd compression
    pub const NUMPRESS_PIC_ZSTD: &str = "MS:1003784";
    /// MS-Numpress short logged float compression followed by zstd compression
    pub const NUMPRESS_SLOF_ZSTD: &str = "MS:1003785";
    /// truncation, delta prediction and zlib compression
    pub const TRUNCATION_DELTA_ZLIB: &str = "MS:1003089";
    /// truncation, linear prediction and zlib compression
    pub const TRUNCATION_LINEAR_ZLIB: &str = "MS:1003090";
}

/// `BinaryDataEncoder_default_numpressSlofErrorTolerance`
pub const DEFAULT_NUMPRESS_SLOF_ERROR_TOLERANCE: f64 = 0.0002;
/// `BinaryDataEncoder_default_numpressLinearErrorTolerance`
pub const DEFAULT_NUMPRESS_LINEAR_ERROR_TOLERANCE: f64 = 2e-9;
/// `BinaryDataEncoder_default_numpressPicErrorTolerance` (fixed by integer rounding)
pub const DEFAULT_NUMPRESS_PIC_ERROR_TOLERANCE: f64 = 0.5;

/// Element precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Precision {
    /// 32-bit float or integer.
    Bits32,
    /// 64-bit float or integer.
    #[default]
    Bits64,
}

/// Byte order of uncompressed or zlib-compressed elements. mzML requires little-endian;
/// mzXML uses big-endian ("network").
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ByteOrder {
    /// Little-endian.
    #[default]
    LittleEndian,
    /// Big-endian.
    BigEndian,
}

/// General-purpose compression applied after precision conversion and numpress.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[non_exhaustive]
pub enum Compression {
    /// No compression.
    #[default]
    None,
    /// zlib (MS:1000574).
    Zlib,
    /// Zstandard (MS:1003780).
    Zstd,
    /// Byte shuffle then Zstandard (MS:1003781). Not combinable with numpress.
    ByteShuffleZstd,
    /// Dictionary encoding then Zstandard (MS:1003782). Not combinable with numpress.
    DictZstd,
}

/// MS-Numpress lossy representation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Numpress {
    /// No numpress.
    #[default]
    None,
    /// Linear prediction (m/z and time).
    Linear,
    /// Positive integer (intensity).
    Pic,
    /// Short logged float (intensity).
    Slof,
}

/// Prediction applied before storage (mzMLb only, see [`mzmlb`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Prediction {
    /// None.
    #[default]
    None,
    /// Delta prediction (MS:1003089).
    Delta,
    /// Linear prediction (MS:1003090).
    Linear,
}

/// Container format. mzMLb payloads are not base64-encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Format {
    /// Base64 text in `<binary>`.
    #[default]
    MzML,
    /// Raw bytes in an HDF5 dataset.
    MzMLb,
}

/// Whether an array holds floating-point or integer values (`BinaryDataArray` versus
/// `IntegerDataArray` in pwiz).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrayKind {
    /// Floating point.
    Float,
    /// Integer.
    Integer,
}

/// Mirror of `BinaryDataEncoder::Config`. Override maps are keyed by binary data array
/// accession, for example [`accession::M_Z_ARRAY`].
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Default precision.
    pub precision: Precision,
    /// Byte order (ignored by numpress and the Zstandard codecs, which are little-endian).
    pub byte_order: ByteOrder,
    /// Default compression.
    pub compression: Compression,
    /// Default numpress mode.
    pub numpress: Numpress,
    /// Fixed point for linear and slof; 0 derives the optimal value.
    pub numpress_fixed_point: f64,
    /// Linear: maximum `|1 - original/decoded|`; 0 disables the check.
    pub numpress_linear_error_tolerance: f64,
    /// Slof: maximum `|1 - original/decoded|`; 0 disables the check.
    pub numpress_slof_error_tolerance: f64,
    /// Linear: absolute accuracy in Th; values <= 0 disable it.
    pub numpress_linear_abs_mass_acc: f64,
    /// Default prediction (mzMLb only).
    pub prediction: Prediction,
    /// Output container.
    pub format: Format,
    /// Mantissa bits to truncate, or -1 to round to integers (mzMLb only).
    pub truncation: i32,
    /// Per-array compression.
    pub compression_overrides: BTreeMap<String, Compression>,
    /// Per-array precision.
    pub precision_overrides: BTreeMap<String, Precision>,
    /// Per-array numpress.
    pub numpress_overrides: BTreeMap<String, Numpress>,
    /// Per-array prediction (applied only when `format` is mzMLb).
    pub prediction_overrides: BTreeMap<String, Prediction>,
    /// Per-array truncation.
    pub truncation_overrides: BTreeMap<String, i32>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            precision: Precision::Bits64,
            byte_order: ByteOrder::LittleEndian,
            compression: Compression::None,
            numpress: Numpress::None,
            numpress_fixed_point: 0.0,
            numpress_linear_error_tolerance: DEFAULT_NUMPRESS_LINEAR_ERROR_TOLERANCE,
            numpress_slof_error_tolerance: DEFAULT_NUMPRESS_SLOF_ERROR_TOLERANCE,
            numpress_linear_abs_mass_acc: -1.0,
            prediction: Prediction::None,
            format: Format::MzML,
            truncation: 0,
            compression_overrides: BTreeMap::new(),
            precision_overrides: BTreeMap::new(),
            numpress_overrides: BTreeMap::new(),
            prediction_overrides: BTreeMap::new(),
            truncation_overrides: BTreeMap::new(),
        }
    }
}

impl Config {
    /// The config msconvert starts from before applying flags: 64-bit default, m/z 64-bit,
    /// intensity 32-bit (msconvert.cpp "precision defaults").
    pub fn msconvert_defaults() -> Self {
        let mut c = Config::default();
        c.precision_overrides
            .insert(accession::M_Z_ARRAY.into(), Precision::Bits64);
        c.precision_overrides
            .insert(accession::INTENSITY_ARRAY.into(), Precision::Bits32);
        c
    }

    /// The config pwiz actually uses for an array of type `array_type` (IO.cpp
    /// `writeBinaryDataArray`): precision, numpress, truncation and compression overrides,
    /// and the prediction override when writing mzMLb.
    pub fn for_array(&self, array_type: &str) -> Config {
        let mut used = self.clone();
        if let Some(&p) = self.precision_overrides.get(array_type) {
            used.precision = p;
        }
        if let Some(&n) = self.numpress_overrides.get(array_type) {
            used.numpress = n;
        }
        if let Some(&t) = self.truncation_overrides.get(array_type) {
            used.truncation = t;
        }
        if let Some(&c) = self.compression_overrides.get(array_type) {
            used.compression = c;
        }
        if self.format == Format::MzMLb
            && let Some(&p) = self.prediction_overrides.get(array_type)
        {
            used.prediction = p;
        }
        used
    }

    fn element_width(&self) -> usize {
        match self.precision {
            Precision::Bits32 => 4,
            Precision::Bits64 => 8,
        }
    }

    fn write_array_config(&self, f: &mut fmt::Formatter<'_>, cvid: &str) -> fmt::Result {
        let numpress = self
            .numpress_overrides
            .get(cvid)
            .copied()
            .unwrap_or(self.numpress);
        let commaspace = if self.compression == Compression::Zlib {
            ", "
        } else {
            " "
        };
        match numpress {
            Numpress::Linear => write!(f, "Compression-Numpress-Linear{commaspace}")?,
            Numpress::Pic => write!(f, "Compression-Numpress-Pic{commaspace}")?,
            Numpress::Slof => write!(f, "Compression-Numpress-Slof{commaspace}")?,
            Numpress::None => {}
        }
        let compression = self
            .compression_overrides
            .get(cvid)
            .copied()
            .unwrap_or(self.compression);
        match compression {
            Compression::Zlib => f.write_str("Compression-Zlib")?,
            Compression::Zstd => f.write_str("Compression-Zstd")?,
            Compression::ByteShuffleZstd => f.write_str("Compression-ByteShuffleZstd")?,
            Compression::DictZstd => f.write_str("Compression-DictZstd")?,
            Compression::None => {
                if numpress == Numpress::None {
                    f.write_str("Compression-None")?
                }
            }
        }
        let precision = self
            .precision_overrides
            .get(cvid)
            .copied()
            .unwrap_or(self.precision);
        match precision {
            Precision::Bits64 => f.write_str(", 64-bit"),
            Precision::Bits32 => f.write_str(", 32-bit"),
        }
    }
}

/// pwiz's `operator<<(ostream&, const BinaryDataEncoder::Config&)`, used in msconvert's
/// output-format line.
impl fmt::Display for Config {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("\n    m/z: ")?;
        self.write_array_config(f, accession::M_Z_ARRAY)?;
        f.write_str("\n    intensity: ")?;
        self.write_array_config(f, accession::INTENSITY_ARRAY)?;
        f.write_str("\n    rt: ")?;
        self.write_array_config(f, accession::TIME_ARRAY)?;
        f.write_str("\n")?;
        f.write_str(match self.byte_order {
            ByteOrder::LittleEndian => "ByteOrder_LittleEndian",
            ByteOrder::BigEndian => "ByteOrder_BigEndian",
        })?;
        f.write_str("\n")
    }
}

/// Codec failure. Messages follow pwiz's wording where it has one.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// A mode, mode combination or CV term this codec (or pwiz) does not support.
    UnsupportedMode(String),
    /// The payload is not a valid encoding: bad base64, truncated numpress stream, wrong
    /// byte count, or an array length different from the one expected.
    Malformed(String),
    /// zlib or Zstandard failed, or decompressed beyond the expected size.
    Compression(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::UnsupportedMode(m) => write!(f, "unsupported binary encoding: {m}"),
            Error::Malformed(m) => write!(f, "malformed binary data: {m}"),
            Error::Compression(m) => write!(f, "binary data compression: {m}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<mzd::ZstdError> for Error {
    fn from(e: mzd::ZstdError) -> Self {
        Error::Compression(e.to_string())
    }
}

impl From<base64::Base64Error> for Error {
    fn from(e: base64::Base64Error) -> Self {
        Error::Malformed(e.to_string())
    }
}

fn unsupported(msg: impl Into<String>) -> Error {
    Error::UnsupportedMode(msg.into())
}

fn malformed(msg: impl Into<String>) -> Error {
    Error::Malformed(msg.into())
}

/// A CV term pwiz writes on a `<binaryDataArray>`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CvTerm {
    /// Accession, for example `MS:1000574`.
    pub accession: &'static str,
    /// PSI-MS name.
    pub name: &'static str,
}

const fn term(accession: &'static str, name: &'static str) -> CvTerm {
    CvTerm { accession, name }
}

/// Look up the name of an encoding term this crate knows.
pub fn term_name(acc: &str) -> Option<&'static str> {
    ALL_TERMS
        .iter()
        .find(|t| t.accession == acc)
        .map(|t| t.name)
}

const ALL_TERMS: &[CvTerm] = &[
    term(accession::INTEGER_32, "32-bit integer"),
    term(accession::FLOAT_32, "32-bit float"),
    term(accession::INTEGER_64, "64-bit integer"),
    term(accession::FLOAT_64, "64-bit float"),
    term(accession::NO_COMPRESSION, "no compression"),
    term(accession::ZLIB, "zlib compression"),
    term(accession::ZSTD, "zstd compression"),
    term(
        accession::BYTE_SHUFFLED_ZSTD,
        "byte-shuffled zstd compression",
    ),
    term(
        accession::DICTIONARY_ZSTD,
        "dictionary-encoded zstd compression",
    ),
    term(
        accession::NUMPRESS_LINEAR,
        "MS-Numpress linear prediction compression",
    ),
    term(
        accession::NUMPRESS_PIC,
        "MS-Numpress positive integer compression",
    ),
    term(
        accession::NUMPRESS_SLOF,
        "MS-Numpress short logged float compression",
    ),
    term(
        accession::NUMPRESS_LINEAR_ZLIB,
        "MS-Numpress linear prediction compression followed by zlib compression",
    ),
    term(
        accession::NUMPRESS_PIC_ZLIB,
        "MS-Numpress positive integer compression followed by zlib compression",
    ),
    term(
        accession::NUMPRESS_SLOF_ZLIB,
        "MS-Numpress short logged float compression followed by zlib compression",
    ),
    term(
        accession::NUMPRESS_LINEAR_ZSTD,
        "MS-Numpress linear prediction compression followed by zstd compression",
    ),
    term(
        accession::NUMPRESS_PIC_ZSTD,
        "MS-Numpress positive integer compression followed by zstd compression",
    ),
    term(
        accession::NUMPRESS_SLOF_ZSTD,
        "MS-Numpress short logged float compression followed by zstd compression",
    ),
    term(
        accession::TRUNCATION_DELTA_ZLIB,
        "truncation, delta prediction and zlib compression",
    ),
    term(
        accession::TRUNCATION_LINEAR_ZLIB,
        "truncation, linear prediction and zlib compression",
    ),
];

fn known(acc: &'static str) -> CvTerm {
    term(acc, term_name(acc).expect("term is in ALL_TERMS"))
}

/// The encoding CV terms pwiz's mzML writer emits for an array encoded with `used` (the
/// config returned by the encoder, after any numpress fallback), in pwiz's order.
pub fn cv_terms(used: &Config, kind: ArrayKind) -> Vec<CvTerm> {
    let mut terms = Vec::with_capacity(3);
    let word32 = match kind {
        ArrayKind::Float => accession::FLOAT_32,
        ArrayKind::Integer => accession::INTEGER_32,
    };
    if used.numpress == Numpress::None {
        terms.push(known(match (used.precision, kind) {
            (Precision::Bits32, _) => word32,
            (Precision::Bits64, ArrayKind::Float) => accession::FLOAT_64,
            (Precision::Bits64, ArrayKind::Integer) => accession::INTEGER_64,
        }));
    }
    match used.prediction {
        Prediction::Linear => terms.push(known(accession::TRUNCATION_LINEAR_ZLIB)),
        Prediction::Delta => terms.push(known(accession::TRUNCATION_DELTA_ZLIB)),
        Prediction::None => {}
    }
    let plain = used.numpress == Numpress::None;
    let (zlib, zstd) = match used.compression {
        Compression::None => {
            if plain {
                terms.push(known(accession::NO_COMPRESSION));
            }
            (false, false)
        }
        Compression::Zlib => {
            if plain {
                terms.push(known(accession::ZLIB));
            }
            (true, false)
        }
        Compression::Zstd => {
            if plain {
                terms.push(known(accession::ZSTD));
            }
            (false, true)
        }
        Compression::ByteShuffleZstd => {
            terms.push(known(accession::BYTE_SHUFFLED_ZSTD));
            (false, true)
        }
        Compression::DictZstd => {
            terms.push(known(accession::DICTIONARY_ZSTD));
            (false, true)
        }
    };
    let pick = |base, with_zlib, with_zstd| {
        if zlib {
            with_zlib
        } else if zstd {
            with_zstd
        } else {
            base
        }
    };
    let numpress_term = match used.numpress {
        Numpress::Linear => Some(pick(
            accession::NUMPRESS_LINEAR,
            accession::NUMPRESS_LINEAR_ZLIB,
            accession::NUMPRESS_LINEAR_ZSTD,
        )),
        Numpress::Pic => Some(pick(
            accession::NUMPRESS_PIC,
            accession::NUMPRESS_PIC_ZLIB,
            accession::NUMPRESS_PIC_ZSTD,
        )),
        Numpress::Slof => Some(pick(
            accession::NUMPRESS_SLOF,
            accession::NUMPRESS_SLOF_ZLIB,
            accession::NUMPRESS_SLOF_ZSTD,
        )),
        Numpress::None => None,
    };
    if let Some(t) = numpress_term {
        // pwiz writes a word-size term too, "to make output standards-compliant".
        terms.push(known(word32));
        terms.push(known(t));
    }
    terms
}

/// Result of encoding one array.
///
/// Writer flow, as in pwiz's IO.cpp `writeBinaryDataArray`:
/// - mzML: write `cv_terms`, `encodedLength = encoded_length()`, and `text()` in `<binary>`.
/// - mzMLb: when `config.numpress` is not `None`, store `data` as an opaque dataset
///   (`..._numpress_linear` etc.) with `encodedLength = encoded_length()`. Otherwise `data`
///   is empty and `encodedLength` is 0: pwiz never runs the encoder for these arrays, so the
///   writer stores a typed `_float`/`_double`/`_int64` dataset itself, using
///   [`mzmlb::truncate_and_predict`] for float arrays. This includes numpress arrays that
///   fell back because their error exceeded the tolerance.
#[derive(Debug, Clone, PartialEq)]
pub struct EncodedArray {
    /// Base64 text (mzML) or raw numpress bytes (mzMLb); see the type docs for when it is
    /// empty.
    pub data: Vec<u8>,
    /// Bytes before base64 encoding (pwiz's `binaryByteCount`).
    pub binary_byte_count: usize,
    /// Config actually used: per-array overrides applied, numpress cleared on fallback.
    pub config: Config,
    /// CV terms pwiz writes for this array, in order.
    pub cv_terms: Vec<CvTerm>,
}

impl EncodedArray {
    /// The base64 text, for mzML. `None` for mzMLb, whose payload is raw bytes.
    pub fn text(&self) -> Option<&str> {
        match self.config.format {
            Format::MzML => std::str::from_utf8(&self.data).ok(),
            Format::MzMLb => None,
        }
    }

    /// The `encodedLength` attribute value.
    pub fn encoded_length(&self) -> usize {
        self.data.len()
    }
}

/// Encode a float array of type `array_type` (an accession) the way pwiz's mzML/mzMLb writer
/// does: resolve per-array overrides, encode, and pick the CV terms. mzXML writers, which
/// need big-endian output, use [`Encoder`] directly.
pub fn encode(data: &[f64], config: &Config, array_type: &str) -> Result<EncodedArray, Error> {
    let resolved = check_writer_config(config, array_type)?;
    let (data, binary_byte_count, used) = if skip_encoder(&resolved) {
        (Vec::new(), 0, resolved)
    } else {
        Encoder::new(resolved).encode(data)?
    };
    let cv_terms = cv_terms(&used, ArrayKind::Float);
    Ok(EncodedArray {
        data,
        binary_byte_count,
        config: used,
        cv_terms,
    })
}

/// Encode an integer array (pwiz `IntegerDataArray`). Numpress never applies to these.
pub fn encode_integers(
    data: &[i64],
    config: &Config,
    array_type: &str,
) -> Result<EncodedArray, Error> {
    let resolved = check_writer_config(config, array_type)?;
    let (data, binary_byte_count, used) = if skip_encoder(&resolved) {
        (Vec::new(), 0, resolved)
    } else {
        Encoder::new(resolved).encode_integers(data)?
    };
    let cv_terms = cv_terms(&used, ArrayKind::Integer);
    Ok(EncodedArray {
        data,
        binary_byte_count,
        config: used,
        cv_terms,
    })
}

/// pwiz's mzMLb writer runs the encoder only for numpress arrays (IO.cpp
/// `if (!mzMLb_os || usedConfig.numpress != Numpress_None)`).
fn skip_encoder(used: &Config) -> bool {
    used.format == Format::MzMLb && used.numpress == Numpress::None
}

/// Writer-level checks from IO.cpp: little-endian only, and no byte-shuffled or dictionary
/// Zstandard with numpress (checked against the writer-level, not per-array, numpress
/// setting, as pwiz does). Returns the per-array config.
fn check_writer_config(config: &Config, array_type: &str) -> Result<Config, Error> {
    let resolved = config.for_array(array_type);
    if resolved.byte_order == ByteOrder::BigEndian {
        return Err(unsupported(
            "[IO::write()] mzML: must use little endian encoding.",
        ));
    }
    if config.numpress != Numpress::None {
        match resolved.compression {
            Compression::ByteShuffleZstd => {
                return Err(unsupported(
                    "[IO::write()] Cannot combine byte-shuffling encoding Zstd with MS-Numpress.",
                ));
            }
            Compression::DictZstd => {
                return Err(unsupported(
                    "[IO::write()] Cannot combine dictionary encoding Zstd with MS-Numpress.",
                ));
            }
            _ => {}
        }
    }
    Ok(resolved)
}

/// A decoded array, routed the way pwiz's reader routes it.
#[derive(Debug, Clone, PartialEq)]
pub enum DecodedArray {
    /// Float array (`BinaryDataArray`).
    Float(Vec<f64>),
    /// Integer array (`IntegerDataArray`).
    Integer(Vec<i64>),
}

impl DecodedArray {
    /// The values if this is a float array.
    pub fn as_f64(&self) -> Option<&[f64]> {
        match self {
            DecodedArray::Float(v) => Some(v),
            DecodedArray::Integer(_) => None,
        }
    }

    /// The values if this is an integer array.
    pub fn as_i64(&self) -> Option<&[i64]> {
        match self {
            DecodedArray::Integer(v) => Some(v),
            DecodedArray::Float(_) => None,
        }
    }

    /// Number of values.
    pub fn len(&self) -> usize {
        match self {
            DecodedArray::Float(v) => v.len(),
            DecodedArray::Integer(v) => v.len(),
        }
    }

    /// True when there are no values.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// Where a cvParam sits in the PSI-MS ontology, as far as decoding cares.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TermClass {
    /// A child of MS:1000518 "binary data type".
    DataType,
    /// A child of MS:1000572 "binary data compression type".
    Compression,
    /// Anything else (array type, units, user terms): ignored by the codec.
    Other,
}

/// Classifier that knows only the terms this crate implements plus MS:1000520 (16-bit
/// float). Readers should pass a CV-backed classifier to [`config_from_terms`] so that every
/// unimplemented data type or compression term is rejected; this one is for tests and for
/// callers without a CV.
pub fn builtin_term_class(acc: &str) -> TermClass {
    match acc {
        accession::INTEGER_32
        | accession::FLOAT_32
        | accession::INTEGER_64
        | accession::FLOAT_64
        | "MS:1000520" => TermClass::DataType,
        _ if term_name(acc).is_some() => TermClass::Compression,
        _ => TermClass::Other,
    }
}

/// Build the decoding config from a `<binaryDataArray>`'s cvParam accessions (IO.cpp
/// `getConfig`). `classify` places each accession in the CV; a data type or compression term
/// this codec does not implement is an error, as in pwiz, and other terms are ignored.
/// Returns the config and whether the array is read as floats or integers.
pub fn config_from_terms<'a>(
    accessions: impl IntoIterator<Item = &'a str>,
    format: Format,
    classify: impl Fn(&str) -> TermClass,
) -> Result<(Config, ArrayKind), Error> {
    let mut config = Config {
        format,
        ..Config::default()
    };
    let mut prediction_linear = false;
    let mut prediction_delta = false;
    let mut data_type: Option<&str> = None;

    for acc in accessions {
        match acc {
            accession::TRUNCATION_LINEAR_ZLIB => prediction_linear = true,
            accession::TRUNCATION_DELTA_ZLIB => prediction_delta = true,
            accession::INTEGER_32
            | accession::FLOAT_32
            | accession::INTEGER_64
            | accession::FLOAT_64 => {
                if data_type.is_none() {
                    data_type = Some(match acc {
                        accession::INTEGER_32 => accession::INTEGER_32,
                        accession::FLOAT_32 => accession::FLOAT_32,
                        accession::INTEGER_64 => accession::INTEGER_64,
                        _ => accession::FLOAT_64,
                    });
                }
            }
            accession::NO_COMPRESSION => config.compression = Compression::None,
            accession::ZLIB => config.compression = Compression::Zlib,
            accession::ZSTD => config.compression = Compression::Zstd,
            accession::BYTE_SHUFFLED_ZSTD => config.compression = Compression::ByteShuffleZstd,
            accession::DICTIONARY_ZSTD => config.compression = Compression::DictZstd,
            accession::NUMPRESS_LINEAR => config.numpress = Numpress::Linear,
            accession::NUMPRESS_PIC => config.numpress = Numpress::Pic,
            accession::NUMPRESS_SLOF => config.numpress = Numpress::Slof,
            accession::NUMPRESS_LINEAR_ZLIB => {
                config.numpress = Numpress::Linear;
                config.compression = Compression::Zlib;
            }
            accession::NUMPRESS_LINEAR_ZSTD => {
                config.numpress = Numpress::Linear;
                config.compression = Compression::Zstd;
            }
            accession::NUMPRESS_PIC_ZLIB => {
                config.numpress = Numpress::Pic;
                config.compression = Compression::Zlib;
            }
            accession::NUMPRESS_PIC_ZSTD => {
                config.numpress = Numpress::Pic;
                config.compression = Compression::Zstd;
            }
            accession::NUMPRESS_SLOF_ZLIB => {
                config.numpress = Numpress::Slof;
                config.compression = Compression::Zlib;
            }
            accession::NUMPRESS_SLOF_ZSTD => {
                config.numpress = Numpress::Slof;
                config.compression = Compression::Zstd;
            }
            other => match classify(other) {
                TermClass::DataType => {
                    return Err(unsupported(format!(
                        "[IO::HandlerBinaryDataArray] Unknown binary data type: {other}"
                    )));
                }
                TermClass::Compression => {
                    return Err(unsupported(format!(
                        "[IO::HandlerBinaryDataArray] Unknown compression type: {other}"
                    )));
                }
                TermClass::Other => {}
            },
        }
    }

    if prediction_linear {
        config.prediction = Prediction::Linear;
    } else if prediction_delta {
        config.prediction = Prediction::Delta;
    }

    let complex_zstd = matches!(
        config.compression,
        Compression::ByteShuffleZstd | Compression::DictZstd
    );
    if complex_zstd && config.numpress != Numpress::None {
        return Err(unsupported(
            "[IO::HandlerBinaryDataArray] Cannot combine complex Zstd compression with Numpress!",
        ));
    }
    if complex_zstd && format == Format::MzMLb {
        return Err(unsupported(
            "[IO::HandlerBinaryDataArray] Cannot combine advanced Zstd compression with Numpress or mzMLb.",
        ));
    }

    // With mzML and numpress, the data type only says whether pic was used; the values are
    // always floats.
    if config.numpress != Numpress::None && format == Format::MzML {
        data_type = match data_type {
            Some(accession::INTEGER_32) => Some(accession::FLOAT_32),
            Some(accession::INTEGER_64) => Some(accession::FLOAT_64),
            None => {
                return Err(unsupported(
                    "[IO::HandlerBinaryDataArray] Unknown binary data type.",
                ));
            }
            other => other,
        };
    }

    let kind = match data_type {
        Some(accession::FLOAT_32) | Some(accession::INTEGER_32) => {
            if config.numpress == Numpress::None {
                config.precision = Precision::Bits32;
            }
            if data_type == Some(accession::FLOAT_32) {
                ArrayKind::Float
            } else {
                ArrayKind::Integer
            }
        }
        Some(accession::INTEGER_64) => {
            config.precision = Precision::Bits64;
            ArrayKind::Integer
        }
        Some(_) => {
            config.precision = Precision::Bits64;
            ArrayKind::Float
        }
        None => {
            if config.numpress == Numpress::None {
                return Err(unsupported(
                    "[IO::HandlerBinaryDataArray] Missing binary data type.",
                ));
            }
            ArrayKind::Float
        }
    };
    Ok((config, kind))
}

/// Decode a `<binary>` payload given its array's cvParam accessions: parse the terms, decode,
/// and undo any prediction (float arrays only, as pwiz does). `expected_len` is the array
/// length (`arrayLength` or the spectrum's `defaultArrayLength`); when given, decompression
/// is capped to what that many values can need and the decoded length must equal it.
pub fn decode<'a>(
    encoded: &[u8],
    accessions: impl IntoIterator<Item = &'a str>,
    format: Format,
    classify: impl Fn(&str) -> TermClass,
    expected_len: Option<usize>,
) -> Result<DecodedArray, Error> {
    let (config, kind) = config_from_terms(accessions, format, classify)?;
    let encoder = Encoder::new(config);
    match kind {
        ArrayKind::Float => {
            let mut v = encoder.decode(encoded, expected_len)?;
            mzmlb::unpredict(&mut v, encoder.config.precision, encoder.config.prediction);
            Ok(DecodedArray::Float(v))
        }
        ArrayKind::Integer => Ok(DecodedArray::Integer(
            encoder.decode_integers(encoded, expected_len)?,
        )),
    }
}

/// The per-array codec, pwiz's `BinaryDataEncoder`. Its config is used as given: resolve
/// per-array overrides first with [`Config::for_array`]. Unlike [`encode`], it accepts
/// big-endian byte order (mzXML).
#[derive(Debug, Clone)]
pub struct Encoder {
    config: Config,
}

thread_local! {
    /// The thread's zlib encoder. Making one clears a quarter of a megabyte, which costs more than
    /// compressing a small array does.
    static ZLIB: std::cell::RefCell<Option<flate2::write::ZlibEncoder<Vec<u8>>>> =
        const { std::cell::RefCell::new(None) };
}

fn zlib_compress(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    let compressed = ZLIB.with_borrow_mut(|slot| {
        // Out of the slot: after an error it is not used again.
        let mut e = slot.take().unwrap_or_else(|| {
            flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default())
        });
        e.get_mut().reserve(bytes.len() / 2 + 64);
        e.write_all(bytes)?;
        let compressed = e.reset(Vec::new())?;
        *slot = Some(e);
        Ok(compressed)
    });
    compressed.map_err(|err: std::io::Error| {
        Error::Compression(format!(
            "[BinaryDataEncoder::encode()] Compression error? {err}"
        ))
    })
}

/// First allocation for decompressing `len` bytes: what the stated array length needs, but no more
/// than deflate can make of them (1032:1). The length comes from the file, so it is not trusted;
/// output beyond this grows the buffer.
fn first_capacity(len: usize, limit: Option<usize>) -> usize {
    limit.map_or(len.saturating_mul(4), |l| l.min(len.saturating_mul(1032)))
}

fn zlib_decompress(bytes: &[u8], limit: Option<usize>) -> Result<Vec<u8>, Error> {
    let mut out = Vec::with_capacity(first_capacity(bytes.len(), limit));
    let cap = limit.map_or(u64::MAX, |l| (l as u64).saturating_add(1));
    flate2::read::ZlibDecoder::new(bytes)
        .take(cap)
        .read_to_end(&mut out)
        .map_err(|err| {
            Error::Compression(format!("[BinaryDataEncoder::decode()] zlib error: {err}"))
        })?;
    if let Some(l) = limit
        && out.len() > l
    {
        return Err(Error::Compression(format!(
            "zlib stream inflates beyond the {l} bytes the array length allows"
        )));
    }
    Ok(out)
}

/// Value of an `int32` read back from a `float`, as MSVC converts out-of-range values.
fn f32_to_i32(f: f32) -> i32 {
    if (-2_147_483_648.0..2_147_483_648.0).contains(&f) {
        f as i32
    } else {
        i32::MIN
    }
}

impl Encoder {
    /// An encoder using `config` as is.
    pub fn new(config: Config) -> Self {
        Encoder { config }
    }

    /// The config this encoder was built with.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// Apply general-purpose compression (`encode_compress`).
    fn compress(&self, bytes: Vec<u8>, numpress: Numpress) -> Result<Vec<u8>, Error> {
        Ok(match self.config.compression {
            Compression::None => bytes,
            Compression::Zlib => zlib_compress(&bytes)?,
            Compression::Zstd => mzd::compress(&bytes)?,
            Compression::ByteShuffleZstd => {
                if numpress != Numpress::None {
                    return Err(unsupported(
                        "[BinaryDataEncoder::encode()] Compression_ByteShuffleZstd not compatible with Numpress",
                    ));
                }
                mzd::byteshuffle_compress(&bytes, self.config.element_width())?
            }
            Compression::DictZstd => {
                if numpress != Numpress::None {
                    return Err(unsupported(
                        "[BinaryDataEncoder::encode()] Compression_DictZstd not compatible with Numpress",
                    ));
                }
                mzd::dict_compress(&bytes, self.config.element_width())?
            }
        })
    }

    fn finish(&self, bytes: Vec<u8>) -> (Vec<u8>, usize) {
        let n = bytes.len();
        match self.config.format {
            Format::MzMLb => (bytes, n),
            Format::MzML => (base64::encode(&bytes).into_bytes(), n),
        }
    }

    fn big_endian_output(&self) -> bool {
        self.config.byte_order == ByteOrder::BigEndian
            && !matches!(
                self.config.compression,
                Compression::Zstd | Compression::ByteShuffleZstd | Compression::DictZstd
            )
    }

    /// Encode floats. Returns the payload (base64 or raw), the byte count before base64, and
    /// the config actually used (numpress cleared if its error exceeded the tolerance).
    pub fn encode(&self, data: &[f64]) -> Result<(Vec<u8>, usize, Config), Error> {
        let mut used = self.config.clone();
        if data.is_empty() {
            return Ok((Vec::new(), 0, used));
        }

        let mut numpressed = None;
        if used.numpress != Numpress::None {
            let (bytes, fallback) = numpress_with_check(data, &used);
            if fallback {
                used.numpress = Numpress::None;
                if used.format == Format::MzMLb {
                    return Ok((Vec::new(), 0, used));
                }
            } else {
                numpressed = Some(bytes);
            }
        }

        let bytes = match numpressed {
            Some(b) => b,
            None => {
                let big = self.big_endian_output();
                match used.precision {
                    Precision::Bits32 => data
                        .iter()
                        .flat_map(|&d| {
                            let f = d as f32;
                            if big {
                                f.to_be_bytes()
                            } else {
                                f.to_le_bytes()
                            }
                        })
                        .collect(),
                    Precision::Bits64 => data
                        .iter()
                        .flat_map(|&d| {
                            if big {
                                d.to_be_bytes()
                            } else {
                                d.to_le_bytes()
                            }
                        })
                        .collect(),
                }
            }
        };
        let compressed = self.compress(bytes, used.numpress)?;
        let (payload, n) = self.finish(compressed);
        Ok((payload, n, used))
    }

    /// Encode integers. Numpress is ignored, as in pwiz. 32-bit precision goes through
    /// pwiz's `int64 -> int32 -> float -> int32` conversion, so values beyond 2^24 lose
    /// precision exactly as they do in pwiz.
    pub fn encode_integers(&self, data: &[i64]) -> Result<(Vec<u8>, usize, Config), Error> {
        let used = self.config.clone();
        if data.is_empty() {
            return Ok((Vec::new(), 0, used));
        }
        let big = self.big_endian_output();
        let bytes: Vec<u8> = match used.precision {
            Precision::Bits32 => data
                .iter()
                .flat_map(|&v| {
                    let i = f32_to_i32(v as i32 as f32);
                    if big {
                        i.to_be_bytes()
                    } else {
                        i.to_le_bytes()
                    }
                })
                .collect(),
            Precision::Bits64 => data
                .iter()
                .flat_map(|&v| {
                    if big {
                        v.to_be_bytes()
                    } else {
                        v.to_le_bytes()
                    }
                })
                .collect(),
        };
        let compressed = self.compress(bytes, used.numpress)?;
        let (payload, n) = self.finish(compressed);
        Ok((payload, n, used))
    }

    /// Largest decompressed size `n` values can need under this config.
    fn byte_limit(&self, n: usize, numpress: bool) -> usize {
        let width = self.config.element_width();
        if numpress {
            // linear: 16 + 4.5 bytes per value; pic: 4.5; slof: 8 + 2.
            n.saturating_mul(5).saturating_add(16)
        } else if self.config.compression == Compression::DictZstd {
            // header, dictionary values, and indices of at most 8 bytes each
            n.saturating_mul(width + 8).saturating_add(16)
        } else {
            n.saturating_mul(width)
        }
    }

    /// Undo base64 and general-purpose compression. Returns bytes and whether they are
    /// already little-endian (the Zstandard codecs always are).
    fn decompress(
        &self,
        encoded: &[u8],
        expected_len: Option<usize>,
        integers: bool,
    ) -> Result<(Vec<u8>, bool), Error> {
        let bytes = match self.config.format {
            Format::MzMLb => encoded.to_vec(),
            Format::MzML => base64::decode(encoded)?,
        };
        let numpress = self.config.numpress;
        let limit =
            expected_len.map(|n| self.byte_limit(n, !integers && numpress != Numpress::None));
        let width = self.config.element_width();
        Ok(match self.config.compression {
            Compression::None => (bytes, false),
            Compression::Zlib => (zlib_decompress(&bytes, limit)?, false),
            // pwiz 3.0.26121 decompresses numpress+zstd into a buffer it then ignores, so it
            // cannot read MS:1003783-5 arrays back; this decodes them correctly.
            Compression::Zstd => (mzd::decompress(&bytes, limit)?, true),
            Compression::ByteShuffleZstd => {
                if numpress != Numpress::None {
                    return Err(unsupported(
                        "[BinaryDataEncoder::decode()] Compression_ByteShuffleZstd is not compatible with Numpress",
                    ));
                }
                (mzd::byteshuffle_decompress(&bytes, width, limit)?, true)
            }
            Compression::DictZstd => {
                if numpress != Numpress::None {
                    return Err(unsupported(
                        "[BinaryDataEncoder::decode()] Compression_DictZstd is not compatible with Numpress",
                    ));
                }
                (mzd::dict_decompress(&bytes, width, limit)?, true)
            }
        })
    }

    fn check_byte_count(&self, n: usize) -> Result<(), Error> {
        if !n.is_multiple_of(self.config.element_width()) {
            return Err(malformed(
                "[BinaryDataEncoder::copyBuffer()] Bad byteCount.",
            ));
        }
        Ok(())
    }

    fn check_len(actual: usize, expected_len: Option<usize>) -> Result<(), Error> {
        match expected_len {
            Some(n) if n != actual => Err(malformed(format!(
                "[IO::HandlerBinaryDataArray] expected array of size {n}, but decoded array is actually size {actual}."
            ))),
            _ => Ok(()),
        }
    }

    /// Decode floats. With `expected_len`, decompression is capped and the decoded length
    /// must match.
    pub fn decode(&self, encoded: &[u8], expected_len: Option<usize>) -> Result<Vec<f64>, Error> {
        if encoded.is_empty() {
            Self::check_len(0, expected_len)?;
            return Ok(Vec::new());
        }
        let (bytes, little_endian) = self.decompress(encoded, expected_len, false)?;
        let numpress_error = |mode: &str, e: numpress::NumpressError| {
            malformed(format!(
                "BinaryDataEncoder::Impl::decode  error in numpress {mode} decompression: {e}"
            ))
        };
        let values = match self.config.numpress {
            Numpress::Linear => {
                numpress::decode_linear(&bytes).map_err(|e| numpress_error("linear", e))?
            }
            Numpress::Pic => numpress::decode_pic(&bytes).map_err(|e| numpress_error("pic", e))?,
            Numpress::Slof => {
                numpress::decode_slof(&bytes).map_err(|e| numpress_error("slof", e))?
            }
            Numpress::None => {
                self.check_byte_count(bytes.len())?;
                let big = self.config.byte_order == ByteOrder::BigEndian && !little_endian;
                match self.config.precision {
                    Precision::Bits32 => bytes
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .map(|&a| {
                            (if big {
                                f32::from_be_bytes(a)
                            } else {
                                f32::from_le_bytes(a)
                            }) as f64
                        })
                        .collect(),
                    Precision::Bits64 => bytes
                        .as_chunks::<8>()
                        .0
                        .iter()
                        .map(|&a| {
                            if big {
                                f64::from_be_bytes(a)
                            } else {
                                f64::from_le_bytes(a)
                            }
                        })
                        .collect(),
                }
            }
        };
        Self::check_len(values.len(), expected_len)?;
        Ok(values)
    }

    /// Decode integers. Numpress is ignored, as in pwiz. With `expected_len`, decompression
    /// is capped and the decoded length must match.
    pub fn decode_integers(
        &self,
        encoded: &[u8],
        expected_len: Option<usize>,
    ) -> Result<Vec<i64>, Error> {
        if encoded.is_empty() {
            Self::check_len(0, expected_len)?;
            return Ok(Vec::new());
        }
        let (bytes, little_endian) = self.decompress(encoded, expected_len, true)?;
        self.check_byte_count(bytes.len())?;
        let big = self.config.byte_order == ByteOrder::BigEndian && !little_endian;
        let values: Vec<i64> = match self.config.precision {
            Precision::Bits32 => bytes
                .as_chunks::<4>()
                .0
                .iter()
                .map(|&a| {
                    (if big {
                        i32::from_be_bytes(a)
                    } else {
                        i32::from_le_bytes(a)
                    }) as i64
                })
                .collect(),
            Precision::Bits64 => bytes
                .as_chunks::<8>()
                .0
                .iter()
                .map(|&a| {
                    if big {
                        i64::from_be_bytes(a)
                    } else {
                        i64::from_le_bytes(a)
                    }
                })
                .collect(),
        };
        Self::check_len(values.len(), expected_len)?;
        Ok(values)
    }
}

/// Numpress-encode `data` and apply pwiz's accuracy check. Returns the bytes and whether pwiz
/// would fall back to plain encoding (`n >= 0` in BinaryDataEncoder.cpp).
fn numpress_with_check(data: &[f64], config: &Config) -> (Vec<u8>, bool) {
    // n == -1 means "accept"; any n >= 0 means "fall back".
    let mut fallback = false;
    let bytes;
    let tolerance;
    let mut unpressed: Option<Vec<f64>> = None;

    match config.numpress {
        Numpress::Linear => {
            if config.numpress_linear_abs_mass_acc > 0.0 {
                let fp = numpress::optimal_linear_fixed_point_mass(
                    data,
                    config.numpress_linear_abs_mass_acc,
                );
                if fp < 0.0 {
                    // Accuracy unreachable: do not numpress (unless the check below runs and
                    // overrides this, as it does in pwiz).
                    fallback = true;
                    bytes = numpress::encode_linear(data, config.numpress_fixed_point);
                } else {
                    bytes = numpress::encode_linear(data, fp);
                }
            } else {
                bytes = numpress::encode_linear(data, config.numpress_fixed_point);
            }
            tolerance = config.numpress_linear_error_tolerance;
            if tolerance > 0.0 {
                unpressed = numpress::decode_linear(&bytes).ok();
            }
        }
        Numpress::Pic => {
            bytes = numpress::encode_pic(data);
            tolerance = DEFAULT_NUMPRESS_PIC_ERROR_TOLERANCE;
            unpressed = numpress::decode_pic(&bytes).ok();
        }
        Numpress::Slof => {
            bytes = numpress::encode_slof(data, config.numpress_fixed_point);
            tolerance = config.numpress_slof_error_tolerance;
            if tolerance > 0.0 {
                unpressed = numpress::decode_slof(&bytes).ok();
            }
        }
        Numpress::None => unreachable!("numpress_with_check called without numpress"),
    }

    if tolerance != 0.0 {
        fallback = match unpressed {
            Some(u) if u.len() == data.len() => {
                if config.numpress == Numpress::Pic {
                    data.iter()
                        .zip(&u)
                        .any(|(&d, &u)| !u.is_finite() || (d - u).abs() >= 1.0)
                } else {
                    data.iter().zip(&u).any(|(&d, &u)| {
                        if !u.is_finite() || !d.is_finite() {
                            true
                        } else if d == 0.0 {
                            u.abs() > tolerance
                        } else if u == 0.0 {
                            d.abs() > tolerance
                        } else {
                            (1.0 - d / u).abs() > tolerance
                        }
                    })
                }
            }
            _ => true,
        };
    }
    (bytes, fallback)
}
