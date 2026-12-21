// Ported from ProteoWizard pwiz_tools/commandline/msconvert.cpp at ed8dc8a (Apache-2.0). See NOTICE.
//! The msconvert option table, in the order `parseCommandLine` registers it with
//! `boost::program_options` (msconvert.cpp:281-483), plus the hidden positional `args` option
//! (msconvert.cpp:489-495).

/// How an option's tokens are validated and stored (the `po::value<T>` type).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ValueType {
    /// `po::value<string>`
    Str,
    /// `po::value<int>`
    Int,
    /// `po::value<double>`
    Double,
    /// `po::value<bool>`
    Bool,
    /// `po::value<boost::tribool>`
    Tribool,
    /// `po::value<vector<string>>` (not multitoken, not composing)
    StrVec,
}

/// A constant value used for `implicit_value` and `default_value`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ConstValue {
    Str(&'static str),
    Int(i32),
    Double(f64),
    Bool(bool),
    /// `None` is `boost::indeterminate`.
    Tribool(Option<bool>),
}

/// One option as registered with `options_description::add_options`.
#[derive(Clone, Copy, Debug)]
pub struct OptSpec {
    /// Long name; also the key in the variables map.
    pub long: &'static str,
    /// Short name without the dash.
    pub short: Option<char>,
    pub ty: ValueType,
    /// `->zero_tokens()`
    pub zero_tokens: bool,
    /// `->implicit_value(v)`
    pub implicit: Option<ConstValue>,
    /// `->default_value(v)`
    pub default: Option<ConstValue>,
    /// false only for the positional `args` option, which is not part of `od_config` and
    /// therefore not accepted in configuration files.
    pub in_config: bool,
    /// An msconvert-rs extra, not a pwiz option: matched only by its exact name, never as an
    /// abbreviation, so every pwiz prefix and ambiguity message stays as pwiz has it.
    pub extra: bool,
}

impl OptSpec {
    /// `value_semantic::min_tokens()`
    pub fn min_tokens(&self) -> usize {
        if self.zero_tokens || self.implicit.is_some() {
            0
        } else {
            1
        }
    }

    /// `value_semantic::max_tokens()` (no option is multitoken)
    pub fn max_tokens(&self) -> usize {
        if self.zero_tokens { 0 } else { 1 }
    }
}

const fn opt(long: &'static str, short: Option<char>, ty: ValueType) -> OptSpec {
    OptSpec {
        long,
        short,
        ty,
        zero_tokens: false,
        implicit: None,
        default: None,
        in_config: true,
        extra: false,
    }
}

const fn flag(long: &'static str, short: Option<char>) -> OptSpec {
    OptSpec {
        zero_tokens: true,
        ..opt(long, short, ValueType::Bool)
    }
}

const fn with_default(mut s: OptSpec, d: ConstValue) -> OptSpec {
    s.default = Some(d);
    s
}

const fn with_implicit(mut s: OptSpec, v: ConstValue) -> OptSpec {
    s.implicit = Some(v);
    s
}

use ConstValue as C;
use ValueType as T;

/// `BinaryDataEncoder_default_numpressLinearErrorTolerance`
pub const NUMPRESS_LINEAR_DEFAULT_TOLERANCE: f64 =
    rawbridge_msdata::numcodec::DEFAULT_NUMPRESS_LINEAR_ERROR_TOLERANCE;
/// `BinaryDataEncoder_default_numpressSlofErrorTolerance`
pub const NUMPRESS_SLOF_DEFAULT_TOLERANCE: f64 =
    rawbridge_msdata::numcodec::DEFAULT_NUMPRESS_SLOF_ERROR_TOLERANCE;

/// The registration order matters only for error messages that are not sorted; boost sorts the
/// alternatives of an ambiguous prefix, so this order mirrors the source for readability.
pub static OPTIONS: &[OptSpec] = &[
    opt("filelist", Some('f'), T::Str),
    with_default(opt("outdir", Some('o'), T::Str), C::Str(".")),
    opt("config", Some('c'), T::Str),
    with_default(opt("outfile", None, T::Str), C::Str("")),
    with_default(opt("ext", Some('e'), T::Str), C::Str("")),
    flag("mzML", None),
    flag("mzXML", None),
    flag("mz5", None),
    flag("mzMLb", None),
    with_default(opt("mzMLbChunkSize", None, T::Int), C::Int(1048576)),
    with_default(opt("mzMLbCompressionLevel", None, T::Int), C::Int(4)),
    flag("mgf", None),
    flag("text", None),
    flag("ms1", None),
    flag("cms1", None),
    flag("ms2", None),
    flag("cms2", None),
    flag("verbose", Some('v')),
    flag("64", None),
    flag("32", None),
    flag("mz64", None),
    flag("mz32", None),
    flag("inten64", None),
    flag("inten32", None),
    with_default(opt("mzTruncation", None, T::Int), C::Int(0)),
    with_default(opt("intenTruncation", None, T::Int), C::Int(0)),
    flag("mzDelta", None),
    flag("intenDelta", None),
    flag("mzLinear", None),
    flag("intenLinear", None),
    flag("noindex", None),
    opt("contactInfo", Some('i'), T::Str),
    with_implicit(opt("zlib", Some('z'), T::Bool), C::Bool(true)),
    flag("zstd", None),
    flag("mzShuffleZstd", None),
    flag("dictZstd", None),
    with_implicit(
        opt("numpressLinear", None, T::Double),
        C::Double(NUMPRESS_LINEAR_DEFAULT_TOLERANCE),
    ),
    with_implicit(
        opt("numpressLinearAbsTol", None, T::Double),
        C::Double(-1.0),
    ),
    flag("numpressPic", None),
    with_implicit(
        opt("numpressSlof", None, T::Double),
        C::Double(NUMPRESS_SLOF_DEFAULT_TOLERANCE),
    ),
    flag("numpressAll", Some('n')),
    flag("gzip", Some('g')),
    opt("filter", None, T::StrVec),
    opt("chromatogramFilter", None, T::StrVec),
    flag("merge", None),
    opt("runIndexSet", None, T::Str),
    flag("simAsSpectra", None),
    flag("srmAsSpectra", None),
    flag("combineIonMobilitySpectra", None),
    flag("ddaProcessing", None),
    flag("ignoreCalibrationScans", None),
    flag("acceptZeroLengthSpectra", None),
    with_default(flag("ignoreMissingZeroSamples", None), C::Bool(false)),
    with_default(flag("ignoreUnknownInstrumentError", None), C::Bool(false)),
    flag("stripLocationFromSourceFiles", None),
    flag("stripVersionFromSoftware", None),
    with_default(
        with_implicit(
            opt("singleThreaded", None, T::Tribool),
            C::Tribool(Some(true)),
        ),
        C::Tribool(None),
    ),
    with_default(flag("continueOnError", None), C::Bool(false)),
    flag("help", None),
    opt("help-filter", None, T::Str),
    flag("show-examples", None),
    flag("doc", None),
    // msconvert-rs extras (not in pwiz): exact names only
    OptSpec {
        extra: true,
        ..flag("mzPeak", None)
    },
    OptSpec {
        in_config: false,
        ..opt("args", None, T::StrVec)
    },
];

/// Looks up an option by exact long name.
pub fn by_long(name: &str) -> Option<&'static OptSpec> {
    OPTIONS.iter().find(|o| o.long == name)
}
