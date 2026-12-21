// Moved from rawbridge::adapters::thermo's detail.rs (ported from ProteoWizard
// pwiz/data/vendor_readers/Thermo/Reader_Thermo_Detail.cpp/.hpp at ed8dc8a, Apache-2.0; see the
// msconvert-rs NOTICE). The instrument model name parsing (`parse_instrument_model_type`,
// `NAME_TO_MODEL`) is ported from pwiz's vendor_api thermo/RawFileTypes.h at ed8dc8a
// (Apache-2.0): `nameToModelMapping` and `parseInstrumentModelType`, entry for entry and in the
// same order.

//! ProteoWizard's view of a Thermo instrument: the model type it parses from the InstID block,
//! the analyzer it reports for a scan, and the analyzers of the instrument configurations it
//! writes. Shared by rawbridge::adapters::thermo (msconvert-rs's Thermo adapter) and the rawbridge spectra
//! API, so both name a scan's mass analyzer the same way msconvert does.

use crate::Analyzer;

/// pwiz `InstrumentModelType` (vendor_api), restricted to the values Reader_Thermo_Detail maps.
#[allow(non_camel_case_types, missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum InstrumentModelType {
    Unknown,
    MAT253,
    MAT900XP,
    MAT900XP_Trap,
    MAT95XP,
    MAT95XP_Trap,
    SSQ_7000,
    TSQ_7000,
    TSQ,
    Element_2,
    Delta_Plus_XP,
    Delta_Plus_Advantage,
    LCQ_Advantage,
    LCQ_Classic,
    LCQ_Deca,
    LCQ_Deca_XP_Plus,
    Neptune,
    DSQ,
    PolarisQ,
    Surveyor_MSQ,
    Tempus_TOF,
    Trace_DSQ,
    Triton,
    LCQ_Fleet,
    LTQ,
    LTQ_FT,
    LTQ_FT_Ultra,
    LTQ_Orbitrap,
    LTQ_Orbitrap_Classic,
    LTQ_Orbitrap_Discovery,
    LTQ_Orbitrap_XL,
    LTQ_Velos,
    LTQ_Velos_ETD,
    LTQ_Velos_Plus,
    Velos_Pro,
    LTQ_Orbitrap_Velos,
    LTQ_Orbitrap_Velos_Pro,
    LTQ_Orbitrap_Velos_ETD,
    LTQ_Orbitrap_Elite,
    LXQ,
    ITQ_700,
    ITQ_900,
    ITQ_1100,
    GC_Quantum,
    ITQ,
    LTQ_XL,
    LTQ_XL_ETD,
    LTQ_Orbitrap_XL_ETD,
    DFS,
    DSQ_II,
    ISQ,
    ISQ_7000,
    ISQ_LT,
    MALDI_LTQ_XL,
    MALDI_LTQ_Orbitrap,
    MALDI_LTQ_Orbitrap_XL,
    MALDI_LTQ_Orbitrap_Discovery,
    TSQ_Quantum,
    TSQ_Quantum_Access,
    TSQ_Quantum_Access_MAX,
    TSQ_Quantum_Ultra,
    TSQ_Quantum_Ultra_AM,
    TSQ_Vantage_Standard,
    TSQ_Vantage_EMR,
    TSQ_Vantage_AM,
    Element_XR,
    Element_GD,
    GC_IsoLink,
    Exactive,
    Exactive_Plus,
    Q_Exactive,
    Q_Exactive_Plus,
    Q_Exactive_HF,
    Q_Exactive_HF_X,
    Q_Exactive_UHMR,
    Q_Exactive_Focus,
    Q_Exactive_GC_Orbitrap,
    Surveyor_PDA,
    Accela_PDA,
    Orbitrap_Fusion,
    Orbitrap_Fusion_Lumos,
    Orbitrap_Fusion_ETD,
    Orbitrap_Ascend,
    Orbitrap_Excedion_Pro,
    Orbitrap_ID_X,
    Orbitrap_IQ_X,
    TSQ_Quantiva,
    TSQ_Endura,
    TSQ_Altis,
    TSQ_Altis_Plus,
    TSQ_Quantis,
    TSQ_8000,
    TSQ_Quantum_XLS,
    TSQ_8000_Evo,
    TSQ_9000,
    Orbitrap_Exploris_120,
    Orbitrap_Exploris_240,
    Orbitrap_Exploris_GC_240,
    Orbitrap_Exploris_480,
    Orbitrap_Exploris_GC,
    Orbitrap_Eclipse,
    Orbitrap_GC,
    Orbitrap_Astral,
    Orbitrap_Astral_Zoom,
    TSQ_Certis,
    Stellar,
    DeltaPlus_IRMS,
    ThermoQuest_Voyager,
}

use InstrumentModelType as M;

/// Every mapped model type (all but `Unknown`).
pub const ALL_MODELS: &[InstrumentModelType] = &[
    M::MAT253,
    M::MAT900XP,
    M::MAT900XP_Trap,
    M::MAT95XP,
    M::MAT95XP_Trap,
    M::SSQ_7000,
    M::TSQ_7000,
    M::TSQ,
    M::Element_2,
    M::Delta_Plus_XP,
    M::Delta_Plus_Advantage,
    M::LCQ_Advantage,
    M::LCQ_Classic,
    M::LCQ_Deca,
    M::LCQ_Deca_XP_Plus,
    M::Neptune,
    M::DSQ,
    M::PolarisQ,
    M::Surveyor_MSQ,
    M::Tempus_TOF,
    M::Trace_DSQ,
    M::Triton,
    M::LCQ_Fleet,
    M::LTQ,
    M::LTQ_FT,
    M::LTQ_FT_Ultra,
    M::LTQ_Orbitrap,
    M::LTQ_Orbitrap_Classic,
    M::LTQ_Orbitrap_Discovery,
    M::LTQ_Orbitrap_XL,
    M::LTQ_Velos,
    M::LTQ_Velos_ETD,
    M::LTQ_Velos_Plus,
    M::Velos_Pro,
    M::LTQ_Orbitrap_Velos,
    M::LTQ_Orbitrap_Velos_Pro,
    M::LTQ_Orbitrap_Velos_ETD,
    M::LTQ_Orbitrap_Elite,
    M::LXQ,
    M::ITQ_700,
    M::ITQ_900,
    M::ITQ_1100,
    M::GC_Quantum,
    M::ITQ,
    M::LTQ_XL,
    M::LTQ_XL_ETD,
    M::LTQ_Orbitrap_XL_ETD,
    M::DFS,
    M::DSQ_II,
    M::ISQ,
    M::ISQ_7000,
    M::ISQ_LT,
    M::MALDI_LTQ_XL,
    M::MALDI_LTQ_Orbitrap,
    M::MALDI_LTQ_Orbitrap_XL,
    M::MALDI_LTQ_Orbitrap_Discovery,
    M::TSQ_Quantum,
    M::TSQ_Quantum_Access,
    M::TSQ_Quantum_Access_MAX,
    M::TSQ_Quantum_Ultra,
    M::TSQ_Quantum_Ultra_AM,
    M::TSQ_Vantage_Standard,
    M::TSQ_Vantage_EMR,
    M::TSQ_Vantage_AM,
    M::Element_XR,
    M::Element_GD,
    M::GC_IsoLink,
    M::Exactive,
    M::Exactive_Plus,
    M::Q_Exactive,
    M::Q_Exactive_Plus,
    M::Q_Exactive_HF,
    M::Q_Exactive_HF_X,
    M::Q_Exactive_UHMR,
    M::Q_Exactive_Focus,
    M::Q_Exactive_GC_Orbitrap,
    M::Surveyor_PDA,
    M::Accela_PDA,
    M::Orbitrap_Fusion,
    M::Orbitrap_Fusion_Lumos,
    M::Orbitrap_Fusion_ETD,
    M::Orbitrap_Ascend,
    M::Orbitrap_Excedion_Pro,
    M::Orbitrap_ID_X,
    M::Orbitrap_IQ_X,
    M::TSQ_Quantiva,
    M::TSQ_Endura,
    M::TSQ_Altis,
    M::TSQ_Altis_Plus,
    M::TSQ_Quantis,
    M::TSQ_8000,
    M::TSQ_Quantum_XLS,
    M::TSQ_8000_Evo,
    M::TSQ_9000,
    M::Orbitrap_Exploris_120,
    M::Orbitrap_Exploris_240,
    M::Orbitrap_Exploris_GC_240,
    M::Orbitrap_Exploris_480,
    M::Orbitrap_Exploris_GC,
    M::Orbitrap_Eclipse,
    M::Orbitrap_GC,
    M::Orbitrap_Astral,
    M::Orbitrap_Astral_Zoom,
    M::TSQ_Certis,
    M::Stellar,
    M::DeltaPlus_IRMS,
    M::ThermoQuest_Voyager,
];

/// pwiz `MatchType` (RawFileTypes.h): how a [`NAME_TO_MODEL`] entry is compared with the
/// upper-cased model string.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum MatchType {
    Exact,
    Contains,
    ContainsNoSpaces,
    ExactNoSpaces,
}
use MatchType::*;

/// pwiz `nameToModelMapping` (RawFileTypes.h at ed8dc8a), in pwiz order: the first match wins, so
/// the order is part of the mapping (e.g. "Q EXACTIVE HF-X" before "Q EXACTIVE HF" before
/// "Q EXACTIVE"). "predicted" entries are pwiz's own annotation.
#[rustfmt::skip]
const NAME_TO_MODEL: &[(&str, InstrumentModelType, MatchType)] = &[
    ("MAT253", M::MAT253, ExactNoSpaces),
    ("MAT900XP", M::MAT900XP, ExactNoSpaces),
    ("MAT900XPTRAP", M::MAT900XP_Trap, ExactNoSpaces),
    ("MAT95XP", M::MAT95XP, ExactNoSpaces),
    ("MAT95XPTRAP", M::MAT95XP_Trap, ExactNoSpaces),
    ("SSQ7000", M::SSQ_7000, ExactNoSpaces),
    ("TSQ7000", M::TSQ_7000, ExactNoSpaces),
    ("TSQ8000EVO", M::TSQ_8000_Evo, ExactNoSpaces),
    ("TSQ9000", M::TSQ_9000, ExactNoSpaces),
    ("TSQ", M::TSQ, Exact),
    ("ELEMENT2", M::Element_2, ExactNoSpaces),
    ("DELTA PLUSADVANTAGE", M::Delta_Plus_Advantage, Exact),
    ("DELTAPLUSXP", M::Delta_Plus_XP, Exact),
    ("DELTA PLUS IRMS", M::DeltaPlus_IRMS, Exact), // predicted
    ("LCQ ADVANTAGE", M::LCQ_Advantage, Exact),
    ("LCQ CLASSIC", M::LCQ_Classic, Exact),
    ("LCQ DECA", M::LCQ_Deca, Exact),
    ("LCQ DECA XP", M::LCQ_Deca_XP_Plus, Exact),
    ("LCQ DECA XP PLUS", M::LCQ_Deca_XP_Plus, Exact),
    ("NEPTUNE", M::Neptune, Exact),
    ("DSQ", M::DSQ, Exact),
    ("POLARISQ", M::PolarisQ, Exact),
    ("SURVEYOR MSQ", M::Surveyor_MSQ, Exact),
    ("MSQ PLUS", M::Surveyor_MSQ, Exact),
    ("TEMPUS TOF", M::Tempus_TOF, Exact),
    ("TRACE DSQ", M::Trace_DSQ, Exact),
    ("TRITON", M::Triton, Exact),
    ("LTQ", M::LTQ, Exact),
    ("LTQ XL", M::LTQ_XL, Exact),
    ("LTQ FT", M::LTQ_FT, Exact),
    ("LTQ-FT", M::LTQ_FT, Exact),
    ("LTQ FT ULTRA", M::LTQ_FT_Ultra, Exact),
    ("LTQ ORBITRAP", M::LTQ_Orbitrap, Exact),
    ("LTQ ORBITRAP CLASSIC", M::LTQ_Orbitrap_Classic, Exact), // predicted
    ("LTQ ORBITRAP DISCOVERY", M::LTQ_Orbitrap_Discovery, Exact),
    ("LTQ ORBITRAP XL", M::LTQ_Orbitrap_XL, Exact),
    ("ORBITRAP VELOS PRO", M::LTQ_Orbitrap_Velos_Pro, Contains),
    ("LTQ ORBITRAP VELOS/ETD", M::LTQ_Orbitrap_Velos_ETD, Exact),
    ("ORBITRAP VELOS", M::LTQ_Orbitrap_Velos, Contains),
    ("ORBITRAP ELITE", M::LTQ_Orbitrap_Elite, Contains),
    ("VELOS PLUS", M::LTQ_Velos_Plus, Contains),
    ("VELOS PRO", M::Velos_Pro, Contains),
    ("LTQ VELOS", M::LTQ_Velos, Exact),
    ("LTQ VELOS ETD", M::LTQ_Velos_ETD, Exact),
    ("LXQ", M::LXQ, Exact),
    ("LCQ FLEET", M::LCQ_Fleet, Exact),
    ("ITQ 700", M::ITQ_700, Exact),
    ("ITQ 900", M::ITQ_900, Exact),
    ("ITQ 1100", M::ITQ_1100, Exact),
    ("ITQ", M::ITQ, Contains), // predicted
    ("GC QUANTUM", M::GC_Quantum, Exact),
    ("LTQ XL ETD", M::LTQ_XL_ETD, Exact),
    ("LTQ ORBITRAP XL ETD", M::LTQ_Orbitrap_XL_ETD, Exact),
    ("DFS", M::DFS, Exact),
    ("DSQ II", M::DSQ_II, Exact),
    ("ISQ SERIES", M::ISQ, Exact),
    ("ISQEC", M::ISQ, ContainsNoSpaces),
    ("ISQEM", M::ISQ, ContainsNoSpaces),
    ("ISQ 7000", M::ISQ_7000, Exact), // predicted
    ("ISQ LT", M::ISQ_LT, Exact), // predicted
    ("MALDI LTQ XL", M::MALDI_LTQ_XL, Exact),
    ("MALDI LTQ ORBITRAP", M::MALDI_LTQ_Orbitrap, Exact),
    ("TSQ QUANTUM", M::TSQ_Quantum, Exact),
    ("TSQ QUANTUM ACCESS MAX", M::TSQ_Quantum_Access_MAX, Contains), // predicted
    ("TSQ QUANTUM ACCESS", M::TSQ_Quantum_Access, Contains),
    ("TSQ QUANTUM ULTRA", M::TSQ_Quantum_Ultra, Exact),
    ("TSQ QUANTUM ULTRA AM", M::TSQ_Quantum_Ultra_AM, Exact),
    ("TSQ VANTAGE STANDARD", M::TSQ_Vantage_Standard, Exact),
    ("TSQ VANTAGE EMR", M::TSQ_Vantage_EMR, Exact),
    ("TSQ VANTAGE AM", M::TSQ_Vantage_AM, Exact),
    ("TSQ QUANTIVA", M::TSQ_Quantiva, Exact),
    ("TSQ ENDURA", M::TSQ_Endura, Exact),
    ("TSQ ALTIS", M::TSQ_Altis, Exact),
    ("TSQ ALTIS PLUS", M::TSQ_Altis_Plus, Exact),
    ("TSQ QUANTIS", M::TSQ_Quantis, Exact),
    ("TSQ CERTIS", M::TSQ_Certis, Exact), // predicted
    ("TSQ QUANTUM XLS", M::TSQ_Quantum_XLS, Exact), // predicted
    ("TSQ 8000", M::TSQ_8000, Exact), // predicted
    ("ELEMENT XR", M::Element_XR, Exact),
    ("ELEMENT GD", M::Element_GD, Exact),
    ("GC ISOLINK", M::GC_IsoLink, Exact),
    ("ORBITRAP ID-X", M::Orbitrap_ID_X, Exact),
    ("ORBITRAP IQ-X", M::Orbitrap_IQ_X, Exact), // predicted
    ("Q EXACTIVE GC ORBITRAP", M::Q_Exactive_GC_Orbitrap, Contains),
    ("Q EXACTIVE PLUS", M::Q_Exactive_Plus, Contains),
    ("Q EXACTIVE HF-X", M::Q_Exactive_HF_X, Contains),
    ("Q EXACTIVE HF", M::Q_Exactive_HF, Contains),
    ("Q EXACTIVE UHMR", M::Q_Exactive_UHMR, Contains),
    ("Q EXACTIVE FOCUS", M::Q_Exactive_Focus, Contains), // predicted
    ("Q EXACTIVE", M::Q_Exactive, Contains),
    ("EXACTIVE PLUS", M::Exactive_Plus, Contains),
    ("EXACTIVE", M::Exactive, Contains),
    ("ORBITRAP EXPLORIS 120", M::Orbitrap_Exploris_120, Exact),
    ("ORBITRAP EXPLORIS 240", M::Orbitrap_Exploris_240, Exact),
    ("ORBITRAPEXPLORISGC240", M::Orbitrap_Exploris_GC_240, ExactNoSpaces), // predicted
    ("ORBITRAPEXPLORIS240GC", M::Orbitrap_Exploris_GC_240, ExactNoSpaces), // predicted
    ("ORBITRAPEXPLORISGC", M::Orbitrap_Exploris_GC, ContainsNoSpaces), // predicted
    ("ORBITRAP EXPLORIS 480", M::Orbitrap_Exploris_480, Exact),
    ("ORBITRAP EXCEDION PRO", M::Orbitrap_Excedion_Pro, Contains),
    ("ORBITRAP EXCEDION", M::Orbitrap_Excedion_Pro, Contains),
    ("ORBITRAP GC", M::Orbitrap_GC, Contains),
    ("ECLIPSE", M::Orbitrap_Eclipse, Contains),
    ("ASTRAL ZOOM", M::Orbitrap_Astral_Zoom, Contains), // predicted
    ("ASTRAL", M::Orbitrap_Astral, Contains),
    ("MALDI LTQ ORBITRAP XL", M::MALDI_LTQ_Orbitrap_XL, Exact),
    ("MALDI LTQ ORBITRAP DISCOVERY", M::MALDI_LTQ_Orbitrap_Discovery, Exact),
    ("VOYAGER", M::ThermoQuest_Voyager, Contains), // predicted
    ("FUSION ETD", M::Orbitrap_Fusion_ETD, Contains),
    ("FUSION LUMOS", M::Orbitrap_Fusion_Lumos, Contains),
    ("FUSION", M::Orbitrap_Fusion, Contains),
    ("ASCEND", M::Orbitrap_Ascend, Contains),
    ("SURVEYOR PDA", M::Surveyor_PDA, Exact),
    ("ACCELA PDA", M::Accela_PDA, Exact),
    ("STELLAR", M::Stellar, Contains),
];

/// pwiz `parseInstrumentModelType` (RawFileTypes.h at ed8dc8a): upper-case the InstID string,
/// also form it with every space removed, and return the type of the first [`NAME_TO_MODEL`]
/// entry that matches. No match is `Unknown`, which gives pwiz's unknown-instrument behaviour
/// ("Thermo Electron instrument model", an "instrument model" userParam, and an error with
/// `unknownInstrumentIsError`).
pub fn parse_instrument_model_type(model: &str) -> InstrumentModelType {
    // boost to_upper_copy with the default (C) locale upper-cases ASCII only.
    let upper = model.to_ascii_uppercase();
    let no_spaces = upper.replace(' ', "");
    for &(name, t, how) in NAME_TO_MODEL {
        let hit = match how {
            Exact => upper == name,
            ExactNoSpaces => no_spaces == name,
            Contains => upper.contains(name),
            ContainsNoSpaces => no_spaces.contains(name),
        };
        if hit {
            return t;
        }
    }
    M::Unknown
}

/// Families the instrument configuration templates and analyzer translation distinguish.
pub fn is_lcq_family(t: InstrumentModelType) -> bool {
    matches!(
        t,
        M::LCQ_Advantage
            | M::LCQ_Classic
            | M::LCQ_Deca
            | M::LCQ_Deca_XP_Plus
            | M::LCQ_Fleet
            | M::PolarisQ
            | M::ITQ_700
            | M::ITQ_900
            | M::ITQ
    )
}

/// True for models whose FTMS analyzer is an FT-ICR cell.
pub fn is_ft_icr_family(t: InstrumentModelType) -> bool {
    matches!(t, M::LTQ_FT | M::LTQ_FT_Ultra | M::Unknown)
}

/// pwiz vendor_api `MassAnalyzerType`.
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MassAnalyzerType {
    Unknown,
    LinearIonTrap,
    QuadrupoleIonTrap,
    Orbitrap,
    Fticr,
    Tof,
    TripleQuadrupole,
    SingleQuadrupole,
    MagneticSector,
    Astral,
}

/// pwiz `RawFile` model detection from the InstID block's instrument `name` and `model`
/// strings. pwiz RawFile.cpp (ed8dc8a): "HACK: disambiguate LTQ Velos/Orbitrap Velos, and
/// LTQ/LTQ-FT" parses the InstID name in place of these two model strings; an unknown model
/// string then falls back to the name. pwiz's second hack (an "LTQ Orbitrap" model with an empty
/// name takes "Model" from the tune data, for some broken Exactive files) is not ported.
pub fn instrument_model_type(name: &str, model: &str) -> InstrumentModelType {
    let model_string = match model {
        "LTQ Velos" | "LTQ" => name,
        m => m,
    };
    match parse_instrument_model_type(model_string) {
        M::Unknown => parse_instrument_model_type(name),
        t => t,
    }
}

/// The analyzer of a scan as pwiz's vendor API reports it, from the scan event's analyzer code.
pub fn mass_analyzer_type(
    analyzer: Option<Analyzer>,
    model: InstrumentModelType,
) -> MassAnalyzerType {
    use Analyzer as A;
    match analyzer {
        Some(A::ITMS) if is_lcq_family(model) => MassAnalyzerType::QuadrupoleIonTrap,
        Some(A::ITMS) => MassAnalyzerType::LinearIonTrap,
        Some(A::FTMS) if is_ft_icr_family(model) => MassAnalyzerType::Fticr,
        Some(A::FTMS) => MassAnalyzerType::Orbitrap,
        Some(A::TQMS) => MassAnalyzerType::TripleQuadrupole,
        Some(A::SQMS) => MassAnalyzerType::SingleQuadrupole,
        Some(A::TOFMS) => MassAnalyzerType::Tof,
        Some(A::Sector) => MassAnalyzerType::MagneticSector,
        // Code 7, the Orbitrap Astral's analyzer (pwiz reports ASTMS, MS:1003379).
        Some(A::ASTMS) => MassAnalyzerType::Astral,
        None => MassAnalyzerType::Unknown,
    }
}

/// The last analyzer of each instrument configuration pwiz creates for `model`, in order
/// (`createInstrumentConfigurations`). A model without a template gets one configuration built
/// from the analyzer of the run's first scan, `first_scan` (none when that analyzer has no
/// template either). A scan's configuration is the first whose last analyzer is the scan's
/// analyzer; a scan with no such configuration has none. rawbridge::adapters::thermo builds the full
/// configurations; its tests check they end in these analyzers for every model.
pub fn configured_analyzers(
    model: InstrumentModelType,
    first_scan: MassAnalyzerType,
) -> Vec<MassAnalyzerType> {
    use MassAnalyzerType as T;
    match model {
        M::Q_Exactive
        | M::Q_Exactive_Plus
        | M::Q_Exactive_HF
        | M::Q_Exactive_HF_X
        | M::Q_Exactive_UHMR
        | M::Q_Exactive_Focus
        | M::Q_Exactive_GC_Orbitrap
        | M::Orbitrap_Exploris_120
        | M::Orbitrap_Exploris_240
        | M::Orbitrap_Exploris_GC_240
        | M::Orbitrap_Exploris_480
        | M::Orbitrap_Exploris_GC
        | M::Orbitrap_GC
        | M::Orbitrap_Excedion_Pro
        | M::Exactive
        | M::Exactive_Plus => vec![T::Orbitrap],
        M::Orbitrap_Astral | M::Orbitrap_Astral_Zoom => vec![T::Orbitrap, T::Astral],
        M::LTQ_FT | M::LTQ_FT_Ultra => vec![T::Fticr, T::LinearIonTrap],
        M::Orbitrap_Fusion
        | M::Orbitrap_Fusion_Lumos
        | M::Orbitrap_Fusion_ETD
        | M::Orbitrap_Ascend
        | M::Orbitrap_ID_X
        | M::Orbitrap_IQ_X
        | M::Orbitrap_Eclipse
        | M::LTQ_Orbitrap
        | M::LTQ_Orbitrap_Classic
        | M::LTQ_Orbitrap_Discovery
        | M::LTQ_Orbitrap_XL
        | M::LTQ_Orbitrap_XL_ETD
        | M::MALDI_LTQ_Orbitrap
        | M::MALDI_LTQ_Orbitrap_XL
        | M::MALDI_LTQ_Orbitrap_Discovery
        | M::LTQ_Orbitrap_Velos
        | M::LTQ_Orbitrap_Velos_Pro
        | M::LTQ_Orbitrap_Velos_ETD
        | M::LTQ_Orbitrap_Elite => vec![T::Orbitrap, T::LinearIonTrap],
        M::LCQ_Advantage
        | M::LCQ_Classic
        | M::LCQ_Deca
        | M::LCQ_Deca_XP_Plus
        | M::LCQ_Fleet
        | M::PolarisQ
        | M::ITQ_700
        | M::ITQ_900
        | M::ITQ => vec![T::QuadrupoleIonTrap],
        M::LTQ
        | M::LXQ
        | M::LTQ_XL
        | M::LTQ_XL_ETD
        | M::ITQ_1100
        | M::MALDI_LTQ_XL
        | M::LTQ_Velos
        | M::LTQ_Velos_ETD
        | M::LTQ_Velos_Plus
        | M::Velos_Pro
        | M::Stellar => vec![T::LinearIonTrap],
        // Single quadrupoles and triple quadrupoles both end in a quadrupole: pwiz translates
        // both SingleQuadrupole and TripleQuadrupole scans to it.
        M::SSQ_7000
        | M::Surveyor_MSQ
        | M::DSQ
        | M::DSQ_II
        | M::ISQ
        | M::ISQ_7000
        | M::ISQ_LT
        | M::Trace_DSQ
        | M::GC_IsoLink
        | M::ThermoQuest_Voyager
        | M::TSQ_7000
        | M::TSQ_8000
        | M::TSQ_8000_Evo
        | M::TSQ_9000
        | M::TSQ
        | M::TSQ_Quantum
        | M::TSQ_Quantum_Access
        | M::TSQ_Quantum_Access_MAX
        | M::TSQ_Quantum_Ultra
        | M::TSQ_Quantum_Ultra_AM
        | M::TSQ_Quantum_XLS
        | M::TSQ_Vantage_Standard
        | M::TSQ_Vantage_EMR
        | M::TSQ_Vantage_AM
        | M::GC_Quantum
        | M::TSQ_Quantiva
        | M::TSQ_Endura
        | M::TSQ_Altis
        | M::TSQ_Altis_Plus
        | M::TSQ_Quantis
        | M::TSQ_Certis => vec![T::SingleQuadrupole],
        M::DFS
        | M::MAT253
        | M::MAT900XP
        | M::MAT900XP_Trap
        | M::MAT95XP
        | M::MAT95XP_Trap
        | M::Element_2
        | M::Element_XR
        | M::Element_GD
        | M::DeltaPlus_IRMS
        | M::Delta_Plus_Advantage
        | M::Delta_Plus_XP => vec![T::MagneticSector],
        // A PDA configuration has no analyzer.
        M::Surveyor_PDA | M::Accela_PDA => vec![T::Unknown],
        // No template: one configuration from the first scan's analyzer.
        M::Tempus_TOF | M::Neptune | M::Triton | M::Unknown => match first_scan {
            T::Fticr
            | T::Orbitrap
            | T::LinearIonTrap
            | T::QuadrupoleIonTrap
            | T::MagneticSector
            | T::Astral => vec![first_scan],
            _ => vec![T::Unknown],
        },
    }
}

/// The analyzer msconvert writes for a scan (the last analyzer of the scan's instrument
/// configuration): the scan's [`mass_analyzer_type`] when one of the run's
/// [`configured_analyzers`] matches it, else `Unknown` (no configuration). Single and triple
/// quadrupole scans are one analyzer here, as pwiz translates both to "quadrupole".
pub fn scan_configuration_analyzer(
    scan: MassAnalyzerType,
    configured: &[MassAnalyzerType],
) -> MassAnalyzerType {
    use MassAnalyzerType as T;
    let key = |t: T| match t {
        T::TripleQuadrupole => T::SingleQuadrupole,
        t => t,
    };
    if scan != T::Unknown && configured.iter().any(|&c| key(c) == key(scan)) {
        scan
    } else {
        T::Unknown
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_table_entry_names_a_model() {
        assert_eq!(NAME_TO_MODEL.len(), 114);
        for &(name, t, _) in NAME_TO_MODEL {
            assert_ne!(t, M::Unknown, "{name}");
            assert_eq!(name, name.to_ascii_uppercase(), "{name}");
        }
    }

    #[test]
    fn scan_analyzer_follows_pwiz() {
        use MassAnalyzerType as T;
        // Orbitrap Fusion: FTMS -> Orbitrap, ITMS -> linear ion trap, both configured.
        let fusion = instrument_model_type("Orbitrap Fusion", "Orbitrap Fusion");
        assert_eq!(fusion, M::Orbitrap_Fusion);
        let configured = configured_analyzers(fusion, T::Orbitrap);
        let ft = mass_analyzer_type(Some(Analyzer::FTMS), fusion);
        let it = mass_analyzer_type(Some(Analyzer::ITMS), fusion);
        assert_eq!(scan_configuration_analyzer(ft, &configured), T::Orbitrap);
        assert_eq!(
            scan_configuration_analyzer(it, &configured),
            T::LinearIonTrap
        );
        // Unknown model: FTMS is FT-ICR; one configuration from the first scan only.
        let unknown = instrument_model_type("", "");
        let configured = configured_analyzers(unknown, T::LinearIonTrap);
        let ft = mass_analyzer_type(Some(Analyzer::FTMS), unknown);
        assert_eq!(ft, T::Fticr);
        assert_eq!(scan_configuration_analyzer(ft, &configured), T::Unknown);
        // The LTQ hack: model "LTQ" takes the name.
        assert_eq!(instrument_model_type("LTQ FT", "LTQ"), M::LTQ_FT);
        // Triple quadrupole scans on a TSQ.
        let tsq = configured_analyzers(M::TSQ_Altis, T::Unknown);
        assert_eq!(
            scan_configuration_analyzer(T::TripleQuadrupole, &tsq),
            T::TripleQuadrupole
        );
    }
}
