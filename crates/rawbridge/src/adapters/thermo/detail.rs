// Ported from ProteoWizard pwiz/data/vendor_readers/Thermo/Reader_Thermo_Detail.cpp and
// Reader_Thermo_Detail.hpp at ed8dc8a (Apache-2.0). See NOTICE.
//
// The instrument model types, their name parsing and the vendor analyzer type live in
// rawbridge_thermo::pwiz (shared with the rawbridge spectra API) and are re-exported here.

//! Vendor enum to CV translation tables and instrument configuration templates.

use rawbridge_msdata::model::*;

pub use rawbridge_thermo::pwiz::{
    ALL_MODELS, InstrumentModelType, MassAnalyzerType, is_ft_icr_family, is_lcq_family,
    parse_instrument_model_type,
};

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

/// pwiz `createInstrumentConfigurations(commonSource, model)`.
pub fn create_instrument_configurations_for_model(
    common_source: &Component,
    model: InstrumentModelType,
) -> Vec<InstrumentConfiguration> {
    let mut configurations: Vec<InstrumentConfiguration> = Vec::new();
    let mut push = |components: &[(CVID, i32)], with_source: bool| {
        let mut ic = InstrumentConfiguration::default();
        if with_source {
            ic.component_list.0.push(common_source.clone());
        }
        for &(cvid, order) in components {
            ic.component_list
                .0
                .push(Component::from_cvid(cvid, order).expect("component CV term"));
        }
        configurations.push(ic);
    };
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
        | M::Orbitrap_Excedion_Pro => push(
            &[
                (MS_quadrupole, 2),
                (MS_orbitrap, 3),
                (MS_inductive_detector, 4),
            ],
            true,
        ),
        M::Exactive | M::Exactive_Plus => {
            push(&[(MS_orbitrap, 2), (MS_inductive_detector, 3)], true)
        }
        M::Orbitrap_Astral | M::Orbitrap_Astral_Zoom => {
            push(
                &[
                    (MS_quadrupole, 2),
                    (MS_orbitrap, 3),
                    (MS_inductive_detector, 4),
                ],
                true,
            );
            push(
                &[
                    (MS_quadrupole, 2),
                    (MS_asymmetric_track_lossless_time_of_flight_analyzer, 3),
                    (MS_electron_multiplier, 4),
                ],
                true,
            );
        }
        M::LTQ_FT | M::LTQ_FT_Ultra => {
            push(&[(MS_FT_ICR, 2), (MS_inductive_detector, 3)], true);
            push(
                &[
                    (MS_radial_ejection_linear_ion_trap, 2),
                    (MS_electron_multiplier, 3),
                ],
                true,
            );
        }
        M::Orbitrap_Fusion
        | M::Orbitrap_Fusion_Lumos
        | M::Orbitrap_Fusion_ETD
        | M::Orbitrap_Ascend
        | M::Orbitrap_ID_X
        | M::Orbitrap_IQ_X
        | M::Orbitrap_Eclipse => {
            push(
                &[
                    (MS_quadrupole, 2),
                    (MS_orbitrap, 3),
                    (MS_inductive_detector, 4),
                ],
                true,
            );
            push(
                &[
                    (MS_quadrupole, 2),
                    (MS_radial_ejection_linear_ion_trap, 3),
                    (MS_electron_multiplier, 4),
                ],
                true,
            );
        }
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
        | M::LTQ_Orbitrap_Elite => {
            push(&[(MS_orbitrap, 2), (MS_inductive_detector, 3)], true);
            push(
                &[
                    (MS_radial_ejection_linear_ion_trap, 2),
                    (MS_electron_multiplier, 3),
                ],
                true,
            );
        }
        M::LCQ_Advantage
        | M::LCQ_Classic
        | M::LCQ_Deca
        | M::LCQ_Deca_XP_Plus
        | M::LCQ_Fleet
        | M::PolarisQ
        | M::ITQ_700
        | M::ITQ_900
        | M::ITQ => push(
            &[(MS_quadrupole_ion_trap, 2), (MS_electron_multiplier, 3)],
            true,
        ),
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
        | M::Stellar => push(
            &[
                (MS_radial_ejection_linear_ion_trap, 2),
                (MS_electron_multiplier, 3),
            ],
            true,
        ),
        M::SSQ_7000
        | M::Surveyor_MSQ
        | M::DSQ
        | M::DSQ_II
        | M::ISQ
        | M::ISQ_7000
        | M::ISQ_LT
        | M::Trace_DSQ
        | M::GC_IsoLink
        | M::ThermoQuest_Voyager => push(&[(MS_quadrupole, 2), (MS_electron_multiplier, 3)], true),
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
        | M::TSQ_Certis => push(
            &[
                (MS_quadrupole, 2),
                (MS_quadrupole, 3),
                (MS_quadrupole, 4),
                (MS_electron_multiplier, 5),
            ],
            true,
        ),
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
        | M::Delta_Plus_XP => push(
            &[(MS_magnetic_sector, 2), (MS_electron_multiplier, 3)],
            true,
        ),
        // TODO: figure out these configurations
        M::Tempus_TOF | M::Neptune | M::Triton => {}
        M::Surveyor_PDA | M::Accela_PDA => push(&[(MS_PDA, 1)], false),
        // unknown configuration
        _ => {}
    }
    configurations
}

/// pwiz `translate(MassAnalyzerType)`.
pub fn translate_analyzer(t: MassAnalyzerType) -> CVID {
    match t {
        MassAnalyzerType::LinearIonTrap => MS_radial_ejection_linear_ion_trap,
        MassAnalyzerType::QuadrupoleIonTrap => MS_quadrupole_ion_trap,
        MassAnalyzerType::Orbitrap => MS_orbitrap,
        MassAnalyzerType::Fticr => MS_FT_ICR,
        MassAnalyzerType::Tof => MS_time_of_flight,
        MassAnalyzerType::TripleQuadrupole => MS_quadrupole,
        MassAnalyzerType::SingleQuadrupole => MS_quadrupole,
        MassAnalyzerType::MagneticSector => MS_magnetic_sector,
        MassAnalyzerType::Astral => MS_asymmetric_track_lossless_time_of_flight_analyzer,
        _ => CVID_Unknown,
    }
}

/// pwiz vendor_api `IonizationType`.
#[allow(missing_docs)]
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

/// pwiz `translateAsInletType`.
pub fn translate_as_inlet_type(t: IonizationType) -> CVID {
    match t {
        IonizationType::FAB => MS_continuous_flow_fast_atom_bombardment,
        IonizationType::ESI => MS_electrospray_inlet,
        IonizationType::NSI => MS_nanospray_inlet,
        IonizationType::TSP => MS_thermospray_inlet,
        _ => CVID_Unknown,
    }
}

/// pwiz vendor_api `PolarityType`.
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PolarityType {
    Unknown,
    Positive,
    Negative,
}

/// pwiz `translate(PolarityType)`.
pub fn translate_polarity(p: PolarityType) -> CVID {
    match p {
        PolarityType::Positive => MS_positive_scan,
        PolarityType::Negative => MS_negative_scan,
        PolarityType::Unknown => CVID_Unknown,
    }
}

/// pwiz vendor_api `ActivationType` flags.
pub mod activation {
    /// No activation recorded (pwiz `ActivationType_Unknown`).
    pub const UNKNOWN: u32 = 0;
    /// Collision-induced dissociation.
    pub const CID: u32 = 1;
    /// Multiphoton dissociation.
    pub const MPD: u32 = 2;
    /// Electron capture dissociation.
    pub const ECD: u32 = 4;
    /// Pulsed-Q dissociation.
    pub const PQD: u32 = 8;
    /// Electron transfer dissociation.
    pub const ETD: u32 = 16;
    /// Higher-energy collisional dissociation (beam-type CID).
    pub const HCD: u32 = 32;
    /// Proton transfer reaction.
    pub const PTR: u32 = 64;
    /// Ultraviolet photodissociation.
    pub const UVPD: u32 = 128;
}

/// pwiz `setActivationType`.
pub fn set_activation_type(activation_type: u32, supplemental: u32, act: &mut Activation) {
    use self::activation as a;
    if activation_type & a::CID != 0 {
        act.set_cv(MS_collision_induced_dissociation);
    }
    if activation_type & a::ETD != 0 {
        act.set_cv(MS_electron_transfer_dissociation);
    }
    if activation_type & a::ECD != 0 {
        act.set_cv(MS_electron_capture_dissociation);
    }
    if activation_type & a::PQD != 0 {
        act.set_cv(MS_pulsed_q_dissociation);
    }
    if activation_type & a::HCD != 0 {
        act.set_cv(MS_HCD);
    }
    if supplemental != a::UNKNOWN {
        if supplemental & a::CID != 0 {
            act.set_cv(MS_supplemental_collision_induced_dissociation);
        } else if supplemental & a::HCD != 0 {
            act.set_cv(MS_supplemental_beam_type_collision_induced_dissociation);
        }
    }
    if activation_type & a::UVPD != 0 {
        act.set_cv(MS_photodissociation);
    }
    // PTR: pwiz writes no activation term ("what does this map to?"; MSV000092002)
    if activation_type & a::MPD != 0 {
        act.set_cv(MS_multiphoton_dissociation);
    }
}

/// pwiz vendor_api `ScanType`.
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScanType {
    Unknown,
    Full,
    Zoom,
    Sim,
    Srm,
    Crm,
    Q1,
    Q3,
}

/// pwiz `MAX_SRM_SCAN_RANGE`: if a Q3 m/z range is larger than this, no SRM chromatogram is made.
pub const MAX_SRM_SCAN_RANGE: f64 = 1.0;

#[cfg(test)]
mod tests {
    use super::*;

    // Reader_Thermo_Test.cpp: every model maps to a CV term and, except three, has a configuration.
    #[test]
    fn every_model_has_term_and_configuration() {
        let source = Component::new(ComponentType::Source, 1);
        for &m in ALL_MODELS {
            let term = translate_as_instrument_model(m);
            assert_ne!(term, CVID_Unknown, "{m:?}");
            assert_ne!(term, MS_Thermo_Electron_instrument_model, "{m:?}");
            let c = create_instrument_configurations_for_model(&source, m);
            match m {
                M::Tempus_TOF | M::Neptune | M::Triton => assert!(c.is_empty()),
                _ => assert!(!c.is_empty(), "{m:?}"),
            }
        }
    }

    /// rawbridge_thermo::pwiz::configured_analyzers (what the rawbridge API uses for a scan's
    /// analyzer) names the last analyzer of every configuration built here, for every model.
    #[test]
    fn configured_analyzers_match_templates() {
        let source = Component::new(ComponentType::Source, 1);
        for &m in ALL_MODELS {
            let configs = create_instrument_configurations_for_model(&source, m);
            if configs.is_empty() {
                continue; // built from the first scan's analyzer in lib.rs
            }
            let built: Vec<CVID> = configs
                .iter()
                .map(|ic| {
                    ic.component_list
                        .iter()
                        .rfind(|c| c.type_ == ComponentType::Analyzer)
                        .and_then(|c| c.params.cv_params.first())
                        .map_or(CVID_Unknown, |p| p.cvid)
                })
                .collect();
            let shared: Vec<CVID> =
                rawbridge_thermo::pwiz::configured_analyzers(m, MassAnalyzerType::Unknown)
                    .into_iter()
                    .map(translate_analyzer)
                    .collect();
            assert_eq!(built, shared, "{m:?}");
        }
    }

    /// Expected types come from pwiz's own `parseInstrumentModelType` (RawFileTypes.h at ed8dc8a,
    /// compiled standalone) run over every `nameToModelMapping` name plus model strings seen in RAW
    /// files and case variants. Shadowed entries map the way pwiz maps them.
    #[test]
    fn model_strings_match_pwiz() {
        #[rustfmt::skip]
        let cases: &[(&str, InstrumentModelType)] = &[
        ("MAT253", M::MAT253),
        ("MAT900XP", M::MAT900XP),
        ("MAT900XPTRAP", M::MAT900XP_Trap),
        ("MAT95XP", M::MAT95XP),
        ("MAT95XPTRAP", M::MAT95XP_Trap),
        ("SSQ7000", M::SSQ_7000),
        ("TSQ7000", M::TSQ_7000),
        ("TSQ8000EVO", M::TSQ_8000_Evo),
        ("TSQ9000", M::TSQ_9000),
        ("TSQ", M::TSQ),
        ("ELEMENT2", M::Element_2),
        ("DELTA PLUSADVANTAGE", M::Delta_Plus_Advantage),
        ("DELTAPLUSXP", M::Delta_Plus_XP),
        ("DELTA PLUS IRMS", M::DeltaPlus_IRMS),
        ("LCQ ADVANTAGE", M::LCQ_Advantage),
        ("LCQ CLASSIC", M::LCQ_Classic),
        ("LCQ DECA", M::LCQ_Deca),
        ("LCQ DECA XP", M::LCQ_Deca_XP_Plus),
        ("LCQ DECA XP PLUS", M::LCQ_Deca_XP_Plus),
        ("NEPTUNE", M::Neptune),
        ("DSQ", M::DSQ),
        ("POLARISQ", M::PolarisQ),
        ("SURVEYOR MSQ", M::Surveyor_MSQ),
        ("MSQ PLUS", M::Surveyor_MSQ),
        ("TEMPUS TOF", M::Tempus_TOF),
        ("TRACE DSQ", M::Trace_DSQ),
        ("TRITON", M::Triton),
        ("LTQ", M::LTQ),
        ("LTQ XL", M::LTQ_XL),
        ("LTQ FT", M::LTQ_FT),
        ("LTQ-FT", M::LTQ_FT),
        ("LTQ FT ULTRA", M::LTQ_FT_Ultra),
        ("LTQ ORBITRAP", M::LTQ_Orbitrap),
        ("LTQ ORBITRAP CLASSIC", M::LTQ_Orbitrap_Classic),
        ("LTQ ORBITRAP DISCOVERY", M::LTQ_Orbitrap_Discovery),
        ("LTQ ORBITRAP XL", M::LTQ_Orbitrap_XL),
        ("ORBITRAP VELOS PRO", M::LTQ_Orbitrap_Velos_Pro),
        ("LTQ ORBITRAP VELOS/ETD", M::LTQ_Orbitrap_Velos_ETD),
        ("ORBITRAP VELOS", M::LTQ_Orbitrap_Velos),
        ("ORBITRAP ELITE", M::LTQ_Orbitrap_Elite),
        ("VELOS PLUS", M::LTQ_Velos_Plus),
        ("VELOS PRO", M::Velos_Pro),
        ("LTQ VELOS", M::LTQ_Velos),
        ("LTQ VELOS ETD", M::LTQ_Velos_ETD),
        ("LXQ", M::LXQ),
        ("LCQ FLEET", M::LCQ_Fleet),
        ("ITQ 700", M::ITQ_700),
        ("ITQ 900", M::ITQ_900),
        ("ITQ 1100", M::ITQ_1100),
        ("ITQ", M::ITQ),
        ("GC QUANTUM", M::GC_Quantum),
        ("LTQ XL ETD", M::LTQ_XL_ETD),
        ("LTQ ORBITRAP XL ETD", M::LTQ_Orbitrap_XL_ETD),
        ("DFS", M::DFS),
        ("DSQ II", M::DSQ_II),
        ("ISQ SERIES", M::ISQ),
        ("ISQEC", M::ISQ),
        ("ISQEM", M::ISQ),
        ("ISQ 7000", M::ISQ_7000),
        ("ISQ LT", M::ISQ_LT),
        ("MALDI LTQ XL", M::MALDI_LTQ_XL),
        ("MALDI LTQ ORBITRAP", M::MALDI_LTQ_Orbitrap),
        ("TSQ QUANTUM", M::TSQ_Quantum),
        ("TSQ QUANTUM ACCESS MAX", M::TSQ_Quantum_Access_MAX),
        ("TSQ QUANTUM ACCESS", M::TSQ_Quantum_Access),
        ("TSQ QUANTUM ULTRA", M::TSQ_Quantum_Ultra),
        ("TSQ QUANTUM ULTRA AM", M::TSQ_Quantum_Ultra_AM),
        ("TSQ VANTAGE STANDARD", M::TSQ_Vantage_Standard),
        ("TSQ VANTAGE EMR", M::TSQ_Vantage_EMR),
        ("TSQ VANTAGE AM", M::TSQ_Vantage_AM),
        ("TSQ QUANTIVA", M::TSQ_Quantiva),
        ("TSQ ENDURA", M::TSQ_Endura),
        ("TSQ ALTIS", M::TSQ_Altis),
        ("TSQ ALTIS PLUS", M::TSQ_Altis_Plus),
        ("TSQ QUANTIS", M::TSQ_Quantis),
        ("TSQ CERTIS", M::TSQ_Certis),
        ("TSQ QUANTUM XLS", M::TSQ_Quantum_XLS),
        ("TSQ 8000", M::TSQ_8000),
        ("ELEMENT XR", M::Element_XR),
        ("ELEMENT GD", M::Element_GD),
        ("GC ISOLINK", M::GC_IsoLink),
        ("ORBITRAP ID-X", M::Orbitrap_ID_X),
        ("ORBITRAP IQ-X", M::Orbitrap_IQ_X),
        ("Q EXACTIVE GC ORBITRAP", M::Q_Exactive_GC_Orbitrap),
        ("Q EXACTIVE PLUS", M::Q_Exactive_Plus),
        ("Q EXACTIVE HF-X", M::Q_Exactive_HF_X),
        ("Q EXACTIVE HF", M::Q_Exactive_HF),
        ("Q EXACTIVE UHMR", M::Q_Exactive_UHMR),
        ("Q EXACTIVE FOCUS", M::Q_Exactive_Focus),
        ("Q EXACTIVE", M::Q_Exactive),
        ("EXACTIVE PLUS", M::Exactive_Plus),
        ("EXACTIVE", M::Exactive),
        ("ORBITRAP EXPLORIS 120", M::Orbitrap_Exploris_120),
        ("ORBITRAP EXPLORIS 240", M::Orbitrap_Exploris_240),
        ("ORBITRAPEXPLORISGC240", M::Orbitrap_Exploris_GC_240),
        ("ORBITRAPEXPLORIS240GC", M::Orbitrap_Exploris_GC_240),
        ("ORBITRAPEXPLORISGC", M::Orbitrap_Exploris_GC),
        ("ORBITRAP EXPLORIS 480", M::Orbitrap_Exploris_480),
        ("ORBITRAP EXCEDION PRO", M::Orbitrap_Excedion_Pro),
        ("ORBITRAP EXCEDION", M::Orbitrap_Excedion_Pro),
        ("ORBITRAP GC", M::Orbitrap_GC),
        ("ECLIPSE", M::Orbitrap_Eclipse),
        ("ASTRAL ZOOM", M::Orbitrap_Astral_Zoom),
        ("ASTRAL", M::Orbitrap_Astral),
        ("MALDI LTQ ORBITRAP XL", M::MALDI_LTQ_Orbitrap_XL),
        ("MALDI LTQ ORBITRAP DISCOVERY", M::MALDI_LTQ_Orbitrap_Discovery),
        ("VOYAGER", M::ThermoQuest_Voyager),
        ("FUSION ETD", M::Orbitrap_Fusion_ETD),
        ("FUSION LUMOS", M::Orbitrap_Fusion_Lumos),
        ("FUSION", M::Orbitrap_Fusion),
        ("ASCEND", M::Orbitrap_Ascend),
        ("SURVEYOR PDA", M::Surveyor_PDA),
        ("ACCELA PDA", M::Accela_PDA),
        ("STELLAR", M::Stellar),
        ("Q Exactive Orbitrap", M::Q_Exactive),
        ("Q Exactive Plus Orbitrap", M::Q_Exactive_Plus),
        ("Q Exactive HF Orbitrap", M::Q_Exactive_HF),
        ("Q Exactive HF-X Orbitrap", M::Q_Exactive_HF_X),
        ("Q Exactive UHMR Orbitrap", M::Q_Exactive_UHMR),
        ("Q Exactive Focus Orbitrap", M::Q_Exactive_Focus),
        ("Q Exactive GC Orbitrap", M::Q_Exactive_GC_Orbitrap),
        ("Exactive Plus Orbitrap", M::Exactive_Plus),
        ("Exactive", M::Exactive),
        ("Orbitrap Exploris 480", M::Orbitrap_Exploris_480),
        ("Orbitrap Exploris 240", M::Orbitrap_Exploris_240),
        ("Orbitrap Exploris 120", M::Orbitrap_Exploris_120),
        ("Orbitrap Exploris GC 240", M::Orbitrap_Exploris_GC_240),
        ("Orbitrap Exploris GC", M::Orbitrap_Exploris_GC),
        ("Orbitrap Astral", M::Orbitrap_Astral),
        ("Orbitrap Astral Zoom", M::Orbitrap_Astral_Zoom),
        ("Orbitrap Fusion", M::Orbitrap_Fusion),
        ("Orbitrap Fusion Lumos", M::Orbitrap_Fusion_Lumos),
        ("Orbitrap Fusion ETD", M::Orbitrap_Fusion_ETD),
        ("Orbitrap Eclipse", M::Orbitrap_Eclipse),
        ("Orbitrap Ascend", M::Orbitrap_Ascend),
        ("Orbitrap ID-X", M::Orbitrap_ID_X),
        ("Orbitrap IQ-X", M::Orbitrap_IQ_X),
        ("Orbitrap Excedion Pro", M::Orbitrap_Excedion_Pro),
        ("Orbitrap Velos Pro", M::LTQ_Orbitrap_Velos_Pro),
        ("LTQ Orbitrap Velos", M::LTQ_Orbitrap_Velos),
        ("LTQ Orbitrap Elite", M::LTQ_Orbitrap_Elite),
        ("Orbitrap Elite", M::LTQ_Orbitrap_Elite),
        ("LTQ Orbitrap XL", M::LTQ_Orbitrap_XL),
        ("LTQ Orbitrap", M::LTQ_Orbitrap),
        ("LTQ Velos", M::LTQ_Velos),
        ("LTQ Velos Pro", M::Velos_Pro),
        ("Velos Pro", M::Velos_Pro),
        ("LTQ", M::LTQ),
        ("LTQ FT", M::LTQ_FT),
        ("LTQ FT Ultra", M::LTQ_FT_Ultra),
        ("TSQ Altis", M::TSQ_Altis),
        ("TSQ Altis Plus", M::TSQ_Altis_Plus),
        ("TSQ Quantiva", M::TSQ_Quantiva),
        ("TSQ Endura", M::TSQ_Endura),
        ("TSQ Quantis", M::TSQ_Quantis),
        ("TSQ Vantage", M::Unknown),
        ("TSQ 8000 Evo", M::TSQ_8000_Evo),
        ("TSQ8000 EVO", M::TSQ_8000_Evo),
        ("TSQ 9000", M::TSQ_9000),
        ("ISQ EC", M::ISQ),
        ("ISQ EM", M::ISQ),
        ("Stellar", M::Stellar),
        ("Orbitrap Stellar", M::Stellar),
        ("Element 2", M::Element_2),
        ("MAT 253", M::MAT253),
        ("orbitrap fusion", M::Orbitrap_Fusion),
        ("q exactive", M::Q_Exactive),
        ("Dionex.PumpNCS3500RS", M::Unknown),
        ("", M::Unknown),
        ("Thermo Electron", M::Unknown),
        ];
        for &(s, m) in cases {
            assert_eq!(parse_instrument_model_type(s), m, "{s:?}");
        }
    }

    #[test]
    fn activation_terms() {
        let mut a = Activation::default();
        set_activation_type(activation::HCD, activation::UNKNOWN, &mut a);
        assert!(a.has_cv_param(MS_HCD));
        let mut a = Activation::default();
        set_activation_type(activation::ETD, activation::HCD, &mut a);
        assert!(a.has_cv_param(MS_electron_transfer_dissociation));
        assert!(a.has_cv_param(MS_supplemental_beam_type_collision_induced_dissociation));
    }
}
