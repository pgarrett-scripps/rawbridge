// Ported from ProteoWizard pwiz/data/vendor_readers/ABI/Reader_ABI_Detail.cpp at ed8dc8a
// (Apache-2.0). See NOTICE. The enums name the vendor-API values that file switches over; their
// members are taken from the switch labels of Reader_ABI_Detail.cpp only.

//! `pwiz::msdata::detail::ABI`: translation of vendor enums to PSI-MS terms.

use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::model::*;

/// The instrument models `Reader_ABI_Detail.cpp` translates.
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InstrumentModel {
    Unknown,
    API100,
    API100LC,
    API150MCA,
    API150EX,
    API165,
    API300,
    API350,
    API365,
    API2000,
    API3000,
    API3200,
    API4000,
    API4500,
    API5000,
    API5500,
    API6500,
    TripleQuad7500,
    API2000QTrap,
    API2500QTrap,
    API3200QTrap,
    API3500QTrap,
    API4000QTrap,
    API4500QTrap,
    API5500QTrap,
    API6500QTrap,
    GenericQTrap,
    API4600TripleTOF,
    API5600TripleTOF,
    API6600TripleTOF,
    ZenoTOF7600,
    QStar,
    QStarPulsarI,
    QStarXL,
    QStarElite,
    NlxTof,
    X500QTOF,
}

impl InstrumentModel {
    /// Every model except `Unknown` (the pwiz test loops over `1..InstrumentModel_Count`).
    pub const ALL_KNOWN: [InstrumentModel; 36] = [
        Self::API100,
        Self::API100LC,
        Self::API150MCA,
        Self::API150EX,
        Self::API165,
        Self::API300,
        Self::API350,
        Self::API365,
        Self::API2000,
        Self::API3000,
        Self::API3200,
        Self::API4000,
        Self::API4500,
        Self::API5000,
        Self::API5500,
        Self::API6500,
        Self::TripleQuad7500,
        Self::API2000QTrap,
        Self::API2500QTrap,
        Self::API3200QTrap,
        Self::API3500QTrap,
        Self::API4000QTrap,
        Self::API4500QTrap,
        Self::API5500QTrap,
        Self::API6500QTrap,
        Self::GenericQTrap,
        Self::API4600TripleTOF,
        Self::API5600TripleTOF,
        Self::API6600TripleTOF,
        Self::ZenoTOF7600,
        Self::QStar,
        Self::QStarPulsarI,
        Self::QStarXL,
        Self::QStarElite,
        Self::NlxTof,
        Self::X500QTOF,
    ];
}

/// The ion source types `Reader_ABI_Detail.cpp` translates.
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IonSourceType {
    Unknown,
    FlowNanoSpray,
    HeatedNebulizer,
    TurboSpray,
    IonSpray,
    Maldi,
    PhotoSpray,
    Medusa,
    Duo,
    None,
}

/// The experiment types `Reader_ABI_Detail.cpp` translates.
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExperimentType {
    MS,
    Product,
    Precursor,
    NeutralGainOrLoss,
    SIM,
    MRM,
}

/// Scan polarity.
#[allow(missing_docs)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Polarity {
    Positive,
    Negative,
    Undefined,
}

/// pwiz `translateAsInstrumentConfiguration`.
pub fn translate_as_instrument_configuration(
    model: InstrumentModel,
    ion_source: IonSourceType,
) -> Result<InstrumentConfiguration> {
    use InstrumentModel::*;
    let mut ic = InstrumentConfiguration::new("IC1");
    ic.set_cv(translate_as_instrument_model(model));

    let mut source = Component::new(ComponentType::Source, 1);
    source.set_cv(translate_as_ion_source(ion_source));

    let c = |cvid: CVID, order: i32| Component::from_cvid(cvid, order).map_err(Error::Model);
    let third = match model {
        // QqQ
        API150MCA | API150EX | API2000 | API3000 | API3200 | API4000 | API4500 | API5000
        | API5500 | API6500 | API100 | API100LC | API165 | API300 | API350 | API365
        | TripleQuad7500 => Some(MS_quadrupole),
        // QqLIT
        API2000QTrap | API2500QTrap | API3200QTrap | API3500QTrap | API4000QTrap | API4500QTrap
        | API5500QTrap | API6500QTrap | GenericQTrap => Some(MS_axial_ejection_linear_ion_trap),
        // QqTOF
        QStar | QStarPulsarI | QStarXL | QStarElite | API4600TripleTOF | API5600TripleTOF
        | API6600TripleTOF | X500QTOF | NlxTof | ZenoTOF7600 => Some(MS_time_of_flight),
        Unknown => None,
    };
    if let Some(third) = third {
        ic.component_list.push(source);
        ic.component_list.push(c(MS_quadrupole, 2)?);
        ic.component_list.push(c(MS_quadrupole, 3)?);
        ic.component_list.push(c(third, 4)?);
        ic.component_list.push(c(MS_electron_multiplier, 5)?);
    }
    Ok(ic)
}

/// pwiz `translateAsInstrumentModel`.
pub fn translate_as_instrument_model(model: InstrumentModel) -> CVID {
    use InstrumentModel::*;
    match model {
        API100 => MS_API_100,
        API100LC => MS_API_100LC,
        API150MCA => MS_API_150EX,
        API150EX => MS_API_150EX,
        API165 => MS_API_165,
        API300 => MS_API_300,
        API350 => MS_API_350,
        API365 => MS_API_365,
        API2000 => MS_API_2000,
        API3000 => MS_API_3000,
        API3200 => MS_API_3200,
        API4000 => MS_API_4000,
        API4500 => MS_Triple_Quad_4500,
        API5000 => MS_API_5000,
        API5500 => MS_Triple_Quad_5500,
        API6500 => MS_Triple_Quad_6500,
        TripleQuad7500 => MS_Triple_Quad_7500,
        API2000QTrap => MS_2000_QTRAP,
        API2500QTrap => MS_2500_QTRAP,
        API3200QTrap => MS_3200_QTRAP,
        API3500QTrap => MS_3500_QTRAP,
        API4000QTrap => MS_4000_QTRAP,
        API4500QTrap => MS_QTRAP_4500,
        API5500QTrap => MS_QTRAP_5500,
        API6500QTrap => MS_QTRAP_6500,
        GenericQTrap => MS_Q_TRAP,
        API4600TripleTOF => MS_TripleTOF_4600,
        API5600TripleTOF => MS_TripleTOF_5600,
        API6600TripleTOF => MS_TripleTOF_6600,
        ZenoTOF7600 => MS_ZenoTOF_7600,
        QStar => MS_QSTAR,
        QStarPulsarI => MS_QSTAR_Pulsar,
        QStarXL => MS_QSTAR_XL,
        QStarElite => MS_QSTAR_Elite,
        NlxTof => MS_TripleTOF_5600,
        X500QTOF => MS_X500R_QTOF,
        Unknown => MS_Applied_Biosystems_instrument_model,
    }
}

/// pwiz `translateAsIonSource`.
pub fn translate_as_ion_source(ion_source: IonSourceType) -> CVID {
    use IonSourceType::*;
    match ion_source {
        Unknown => MS_ionization_type,
        FlowNanoSpray => MS_nanoelectrospray,
        HeatedNebulizer => MS_atmospheric_pressure_chemical_ionization,
        TurboSpray | IonSpray => MS_electrospray_ionization,
        Maldi => MS_matrix_assisted_laser_desorption_ionization,
        PhotoSpray => MS_atmospheric_pressure_photoionization,
        Medusa | Duo | None => CVID_Unknown,
    }
}

/// pwiz `translateAsSpectrumType`.
pub fn translate_as_spectrum_type(experiment_type: ExperimentType) -> CVID {
    use ExperimentType::*;
    match experiment_type {
        MS => MS_MS1_spectrum,
        Product => MS_MSn_spectrum,
        Precursor => MS_precursor_ion_spectrum,
        NeutralGainOrLoss => MS_constant_neutral_loss_spectrum,
        SIM => MS_SIM_spectrum,
        MRM => MS_SRM_spectrum,
    }
}

/// pwiz `translate(Polarity)`.
pub fn translate_polarity(polarity: Polarity) -> CVID {
    match polarity {
        Polarity::Positive => MS_positive_scan,
        Polarity::Negative => MS_negative_scan,
        Polarity::Undefined => CVID_Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Port of the translation loop of Reader_ABI_Test.cpp: every known model translates to a
    /// term, and its configuration has an ionization-type source, a quadrupole first analyzer and
    /// an electron multiplier detector.
    #[test]
    fn all_instrument_models_translate() {
        for model in InstrumentModel::ALL_KNOWN {
            assert_ne!(
                translate_as_instrument_model(model),
                CVID_Unknown,
                "{model:?}"
            );
            let ic = translate_as_instrument_configuration(model, IonSourceType::Unknown).unwrap();
            let comps = &ic.component_list;
            let of = |t: ComponentType| comps.iter().find(|c| c.type_ == t).unwrap();
            assert!(
                of(ComponentType::Source).has_cv_param(MS_ionization_type),
                "{model:?}"
            );
            assert!(
                of(ComponentType::Analyzer).has_cv_param(MS_quadrupole),
                "{model:?}"
            );
            assert!(
                of(ComponentType::Detector).has_cv_param(MS_electron_multiplier),
                "{model:?}"
            );
        }
    }

    #[test]
    fn unknown_model_has_no_components() {
        let ic = translate_as_instrument_configuration(
            InstrumentModel::Unknown,
            IonSourceType::IonSpray,
        )
        .unwrap();
        assert!(ic.component_list.is_empty());
        assert!(ic.has_cv_param(MS_Applied_Biosystems_instrument_model));
    }
}
