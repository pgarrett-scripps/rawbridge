// Ported from ProteoWizard pwiz/data/vendor_readers/Thermo/Reader_Thermo_Detail.cpp and
// Reader_Thermo_Detail.hpp at ed8dc8a (Apache-2.0). See NOTICE.

//! PSI-MS terms of Thermo instruments: the tables `rawbridge convert` (adapters::thermo) and
//! [`crate::RunInfo`] share. They need no msconvert model.

use rawbridge_cv::*;
use rawbridge_thermo::pwiz::{InstrumentModelType, MassAnalyzerType};

use InstrumentModelType as M;

/// pwiz `translateAsInstrumentModel`.
pub fn translate_as_instrument_model(t: InstrumentModelType) -> CVID {
    match t {
        // Finnigan MAT
        M::MAT253 => MS_MAT253,
        M::MAT900XP => MS_MAT900XP,
        M::MAT900XP_Trap => MS_MAT900XP_Trap,
        M::MAT95XP => MS_MAT95XP,
        M::MAT95XP_Trap => MS_MAT95XP_Trap,
        M::SSQ_7000 => MS_SSQ_7000,
        M::TSQ_7000 => MS_TSQ_7000,
        M::TSQ => MS_TSQ,
        // Thermo Electron
        M::Element_2 => MS_Element_2,
        // Thermo Finnigan
        M::Delta_Plus_XP => MS_DELTAplusXP,
        M::Delta_Plus_Advantage => MS_DELTA_plusAdvantage,
        M::LCQ_Advantage => MS_LCQ_Advantage,
        M::LCQ_Classic => MS_LCQ_Classic,
        M::LCQ_Deca => MS_LCQ_Deca,
        M::LCQ_Deca_XP_Plus => MS_LCQ_Deca_XP_Plus,
        M::Neptune => MS_neptune,
        M::DSQ => MS_DSQ,
        M::PolarisQ => MS_PolarisQ,
        M::Surveyor_MSQ => MS_Surveyor_MSQ,
        M::Tempus_TOF => MS_TEMPUS_TOF,
        M::Trace_DSQ => MS_TRACE_DSQ,
        M::Triton => MS_TRITON,
        // Thermo Scientific
        M::LCQ_Fleet => MS_LCQ_Fleet,
        M::LTQ => MS_LTQ,
        M::LTQ_FT => MS_LTQ_FT,
        M::LTQ_FT_Ultra => MS_LTQ_FT_Ultra,
        M::LTQ_Orbitrap => MS_LTQ_Orbitrap,
        M::LTQ_Orbitrap_Classic => MS_LTQ_Orbitrap_Classic,
        M::LTQ_Orbitrap_Discovery => MS_LTQ_Orbitrap_Discovery,
        M::LTQ_Orbitrap_XL => MS_LTQ_Orbitrap_XL,
        M::LTQ_Velos => MS_LTQ_Velos,
        M::LTQ_Velos_ETD => MS_LTQ_Velos_ETD,
        M::LTQ_Velos_Plus => MS_Velos_Plus,
        M::Velos_Pro => MS_Velos_Pro,
        M::LTQ_Orbitrap_Velos => MS_LTQ_Orbitrap_Velos,
        M::LTQ_Orbitrap_Velos_Pro => MS_LTQ_Orbitrap_Velos_Pro,
        M::LTQ_Orbitrap_Velos_ETD => MS_LTQ_Orbitrap_Velos_ETD,
        M::LTQ_Orbitrap_Elite => MS_LTQ_Orbitrap_Elite,
        M::LXQ => MS_LXQ,
        M::ITQ_700 => MS_ITQ_700,
        M::ITQ_900 => MS_ITQ_900,
        M::ITQ_1100 => MS_ITQ_1100,
        M::GC_Quantum => MS_GC_Quantum,
        M::ITQ => MS_ITQ,
        M::LTQ_XL => MS_LTQ_XL,
        M::LTQ_XL_ETD => MS_LTQ_XL_ETD,
        M::LTQ_Orbitrap_XL_ETD => MS_LTQ_Orbitrap_XL_ETD,
        M::DFS => MS_DFS,
        M::DSQ_II => MS_DSQ_II,
        M::ISQ => MS_ISQ,
        M::ISQ_7000 => MS_ISQ_7000,
        M::ISQ_LT => MS_ISQ_LT,
        M::MALDI_LTQ_XL => MS_MALDI_LTQ_XL,
        M::MALDI_LTQ_Orbitrap => MS_MALDI_LTQ_Orbitrap,
        M::MALDI_LTQ_Orbitrap_XL => MS_MALDI_LTQ_Orbitrap_XL,
        M::MALDI_LTQ_Orbitrap_Discovery => MS_MALDI_LTQ_Orbitrap_Discovery,
        M::TSQ_Quantum => MS_TSQ_Quantum,
        M::TSQ_Quantum_Access => MS_TSQ_Quantum_Access,
        M::TSQ_Quantum_Access_MAX => MS_TSQ_Quantum_Access_MAX,
        M::TSQ_Quantum_Ultra => MS_TSQ_Quantum_Ultra,
        M::TSQ_Quantum_Ultra_AM => MS_TSQ_Quantum_Ultra_AM,
        M::TSQ_Vantage_Standard => MS_TSQ_Vantage,
        M::TSQ_Vantage_EMR => MS_TSQ_Vantage,
        M::TSQ_Vantage_AM => MS_TSQ_Vantage,
        M::Element_XR => MS_Element_XR,
        M::Element_GD => MS_Element_GD,
        M::GC_IsoLink => MS_GC_IsoLink,
        M::Exactive => MS_Exactive,
        M::Exactive_Plus => MS_Exactive_Plus,
        M::Q_Exactive => MS_Q_Exactive,
        M::Q_Exactive_Plus => MS_Q_Exactive_Plus,
        M::Q_Exactive_HF => MS_Q_Exactive_HF,
        M::Q_Exactive_HF_X => MS_Q_Exactive_HF_X,
        M::Q_Exactive_UHMR => MS_Q_Exactive_UHMR,
        M::Q_Exactive_Focus => MS_Q_Exactive_Focus,
        M::Q_Exactive_GC_Orbitrap => MS_Q_Exactive_GC_Orbitrap,
        M::Surveyor_PDA => MS_Surveyor_PDA,
        M::Accela_PDA => MS_Accela_PDA,
        M::Orbitrap_Fusion => MS_Orbitrap_Fusion,
        M::Orbitrap_Fusion_Lumos => MS_Orbitrap_Fusion_Lumos,
        M::Orbitrap_Fusion_ETD => MS_Orbitrap_Fusion_ETD,
        M::Orbitrap_Ascend => MS_Orbitrap_Ascend,
        M::Orbitrap_Excedion_Pro => MS_Orbitrap_Excedion_Pro,
        M::Orbitrap_ID_X => MS_Orbitrap_ID_X,
        M::Orbitrap_IQ_X => MS_Orbitrap_IQ_X,
        M::TSQ_Quantiva => MS_TSQ_Quantiva,
        M::TSQ_Endura => MS_TSQ_Endura,
        M::TSQ_Altis => MS_TSQ_Altis,
        M::TSQ_Altis_Plus => MS_TSQ_Altis_Plus,
        M::TSQ_Quantis => MS_TSQ_Quantis,
        M::TSQ_8000 => MS_TSQ_8000,
        M::TSQ_Quantum_XLS => MS_TSQ_Quantum_XLS,
        M::TSQ_8000_Evo => MS_TSQ_8000_Evo,
        M::TSQ_9000 => MS_TSQ_9000,
        M::Orbitrap_Exploris_120 => MS_Orbitrap_Exploris_120,
        M::Orbitrap_Exploris_240 => MS_Orbitrap_Exploris_240,
        M::Orbitrap_Exploris_GC_240 => MS_Orbitrap_Exploris_GC_240,
        M::Orbitrap_Exploris_480 => MS_Orbitrap_Exploris_480,
        M::Orbitrap_Exploris_GC => MS_Orbitrap_Exploris_GC_MS,
        M::Orbitrap_Eclipse => MS_Orbitrap_Eclipse,
        M::Orbitrap_GC => MS_Orbitrap_Exploris_480,
        M::Orbitrap_Astral => MS_Orbitrap_Astral,
        M::Orbitrap_Astral_Zoom => MS_Orbitrap_Astral_Zoom,
        M::TSQ_Certis => MS_TSQ_Certis,
        M::Stellar => MS_Stellar,
        M::DeltaPlus_IRMS => MS_DeltaPlus_IRMS,
        M::ThermoQuest_Voyager => MS_ThermoQuest_Voyager,
        // TODO: is it possible to distiguish between Finnigan MAT and Thermo Electron?
        // `Unknown`; a test holds the known models to a term of their own
        _ => MS_Thermo_Electron_instrument_model,
    }
}

/// pwiz `createInstrumentConfigurations(commonSource, model)`: analyzers and detectors of each
/// configuration with their order. The ion source is before them, with order 1, except where the
/// first part has that order.
pub fn configurations_of_model(model: InstrumentModelType) -> &'static [&'static [(CVID, i32)]] {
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
        | M::Orbitrap_Excedion_Pro => &[&[
            (MS_quadrupole, 2),
            (MS_orbitrap, 3),
            (MS_inductive_detector, 4),
        ]],
        M::Exactive | M::Exactive_Plus => &[&[(MS_orbitrap, 2), (MS_inductive_detector, 3)]],
        M::Orbitrap_Astral | M::Orbitrap_Astral_Zoom => &[
            &[
                (MS_quadrupole, 2),
                (MS_orbitrap, 3),
                (MS_inductive_detector, 4),
            ],
            &[
                (MS_quadrupole, 2),
                (MS_asymmetric_track_lossless_time_of_flight_analyzer, 3),
                (MS_electron_multiplier, 4),
            ],
        ],
        M::LTQ_FT | M::LTQ_FT_Ultra => &[
            &[(MS_FT_ICR, 2), (MS_inductive_detector, 3)],
            &[
                (MS_radial_ejection_linear_ion_trap, 2),
                (MS_electron_multiplier, 3),
            ],
        ],
        M::Orbitrap_Fusion
        | M::Orbitrap_Fusion_Lumos
        | M::Orbitrap_Fusion_ETD
        | M::Orbitrap_Ascend
        | M::Orbitrap_ID_X
        | M::Orbitrap_IQ_X
        | M::Orbitrap_Eclipse => &[
            &[
                (MS_quadrupole, 2),
                (MS_orbitrap, 3),
                (MS_inductive_detector, 4),
            ],
            &[
                (MS_quadrupole, 2),
                (MS_radial_ejection_linear_ion_trap, 3),
                (MS_electron_multiplier, 4),
            ],
        ],
        M::LTQ_Orbitrap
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
        | M::LTQ_Orbitrap_Elite => &[
            &[(MS_orbitrap, 2), (MS_inductive_detector, 3)],
            &[
                (MS_radial_ejection_linear_ion_trap, 2),
                (MS_electron_multiplier, 3),
            ],
        ],
        M::LCQ_Advantage
        | M::LCQ_Classic
        | M::LCQ_Deca
        | M::LCQ_Deca_XP_Plus
        | M::LCQ_Fleet
        | M::PolarisQ
        | M::ITQ_700
        | M::ITQ_900
        | M::ITQ => &[&[(MS_quadrupole_ion_trap, 2), (MS_electron_multiplier, 3)]],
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
        | M::Stellar => &[&[
            (MS_radial_ejection_linear_ion_trap, 2),
            (MS_electron_multiplier, 3),
        ]],
        M::SSQ_7000
        | M::Surveyor_MSQ
        | M::DSQ
        | M::DSQ_II
        | M::ISQ
        | M::ISQ_7000
        | M::ISQ_LT
        | M::Trace_DSQ
        | M::GC_IsoLink
        | M::ThermoQuest_Voyager => &[&[(MS_quadrupole, 2), (MS_electron_multiplier, 3)]],
        M::TSQ_7000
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
        | M::TSQ_Certis => &[&[
            (MS_quadrupole, 2),
            (MS_quadrupole, 3),
            (MS_quadrupole, 4),
            (MS_electron_multiplier, 5),
        ]],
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
        | M::Delta_Plus_XP => &[&[(MS_magnetic_sector, 2), (MS_electron_multiplier, 3)]],
        // TODO: figure out these configurations
        M::Tempus_TOF | M::Neptune | M::Triton => &[],
        M::Surveyor_PDA | M::Accela_PDA => &[&[(MS_PDA, 1)]],
        // unknown configuration
        _ => &[],
    }
}

/// Analyzer and detector of a model without a configuration of its own, from the analyzer of the
/// first scan (pwiz `createInstrumentConfigurations(RawFile&)`).
pub fn configuration_of_analyzer(analyzer: MassAnalyzerType) -> Option<(CVID, CVID)> {
    Some(match analyzer {
        MassAnalyzerType::Fticr => (MS_FT_ICR, MS_inductive_detector),
        MassAnalyzerType::Orbitrap => (MS_orbitrap, MS_inductive_detector),
        MassAnalyzerType::LinearIonTrap => {
            (MS_radial_ejection_linear_ion_trap, MS_electron_multiplier)
        }
        MassAnalyzerType::QuadrupoleIonTrap => (MS_quadrupole_ion_trap, MS_electron_multiplier),
        MassAnalyzerType::MagneticSector => (MS_magnetic_sector, MS_electron_multiplier),
        MassAnalyzerType::Astral => (
            MS_asymmetric_track_lossless_time_of_flight_analyzer,
            MS_electron_multiplier,
        ),
        _ => return None,
    })
}

/// pwiz vendor_api `IonizationType`.
#[allow(missing_docs, clippy::upper_case_acronyms)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IonizationType {
    Unknown,
    EI,
    CI,
    FAB,
    ESI,
    NSI,
    APCI,
    TSP,
    FD,
    MALDI,
    GD,
}

/// The ionization of a scan event.
pub fn ionization_type(ionization: Option<rawbridge_thermo::Ionization>) -> IonizationType {
    use rawbridge_thermo::Ionization as I;
    match ionization {
        Some(I::EI) => IonizationType::EI,
        Some(I::CI) => IonizationType::CI,
        Some(I::FABI) => IonizationType::FAB,
        Some(I::ESI) => IonizationType::ESI,
        Some(I::APCI) => IonizationType::APCI,
        Some(I::NSI) => IonizationType::NSI,
        Some(I::TSI) => IonizationType::TSP,
        Some(I::FDI) => IonizationType::FD,
        Some(I::MALDI) => IonizationType::MALDI,
        Some(I::GDI) => IonizationType::GD,
        None | Some(_) => IonizationType::Unknown,
    }
}

/// pwiz `translateAsIonizationType`.
pub fn translate_as_ionization_type(t: IonizationType) -> CVID {
    match t {
        IonizationType::EI => MS_electron_ionization,
        IonizationType::CI => MS_chemical_ionization,
        IonizationType::FAB => MS_fast_atom_bombardment_ionization,
        IonizationType::ESI => MS_electrospray_ionization,
        IonizationType::NSI => MS_nanoelectrospray,
        IonizationType::APCI => MS_atmospheric_pressure_chemical_ionization,
        IonizationType::FD => MS_field_desorption,
        IonizationType::MALDI => MS_matrix_assisted_laser_desorption_ionization,
        IonizationType::GD => MS_glow_discharge_ionization,
        IonizationType::TSP | IonizationType::Unknown => CVID_Unknown,
    }
}
