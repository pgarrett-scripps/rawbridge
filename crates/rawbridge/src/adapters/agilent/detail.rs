// Ported from ProteoWizard pwiz/data/vendor_readers/Agilent/Reader_Agilent_Detail.cpp and
// Reader_Agilent_Detail.hpp at ed8dc8a (Apache-2.0). See NOTICE.
//
// The MassHunter enumerations that pwiz takes from the vendor API are reduced to the values the
// open decoder reports and the oracle fixtures verify; the numeric codes are the ones stored in the
// data files (MSScan.bin `ScanType`/`IonMode`/`IonPolarity`, Devices.xml `Type`), each recorded in
// docs/differences/reader-agilent.md with the fixture it was observed on.

//! `pwiz::msdata::detail::Agilent` translation tables.

use rawbridge_msdata::model::*;

/// MassHunter `DeviceType` of the mass spectrometer (Devices.xml `<Type>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DeviceType {
    /// Code 2, observed on GC single quadrupoles (5977; MSV000090294).
    Quadrupole,
    /// Code 4, observed on TOFsulfasMS4GHzDualMode+DADSpectra+UVSignal272-NoProfile.d (G6220A).
    TimeOfFlight,
    /// Code 5, observed on the seven 6410 triple-quadrupole fixtures.
    TandemQuadrupole,
    /// Code 6, observed on 3T3-L1_LD.d (G6549A Q-TOF, data-dependent MS/MS with profiles).
    QuadrupoleTimeOfFlight,
}

impl DeviceType {
    /// The Devices.xml type code, when it is a verified mass-spectrometer code.
    pub fn from_code(code: i32) -> Option<Self> {
        match code {
            2 => Some(DeviceType::Quadrupole),
            4 => Some(DeviceType::TimeOfFlight),
            5 => Some(DeviceType::TandemQuadrupole),
            6 => Some(DeviceType::QuadrupoleTimeOfFlight),
            _ => None,
        }
    }
}

/// MassHunter `MSScanType` (MSScan.bin `ScanType`, a bit flag).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum MSScanType {
    /// 1: full scan.
    Scan = 1,
    /// 2: selected ion monitoring.
    SelectedIon = 2,
    /// 256: multiple reaction monitoring.
    MultipleReaction = 256,
    /// 512: product ion scan.
    ProductIon = 512,
    /// 2048: neutral loss scan.
    NeutralLoss = 2048,
}

impl MSScanType {
    /// Codes observed in the fixtures (see the differences file).
    pub fn from_code(code: i32) -> Option<Self> {
        match code {
            1 => Some(MSScanType::Scan),
            2 => Some(MSScanType::SelectedIon),
            256 => Some(MSScanType::MultipleReaction),
            512 => Some(MSScanType::ProductIon),
            2048 => Some(MSScanType::NeutralLoss),
            _ => None,
        }
    }
    pub fn bit(self) -> u32 {
        self as u32
    }
}

/// MassHunter `IonizationMode` (MSScan.bin `IonMode`, a bit flag).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum IonizationMode {
    /// 1: multimode (ESI + APCI) source, which pwiz's table does not translate.
    MultiMode,
    /// 2: electron ionization (MSV000090294).
    Ei,
    /// 32: atmospheric pressure chemical ionization.
    Apci,
    /// 64: electrospray.
    Esi,
    /// 512: nanoelectrospray (PXD032664: pwiz writes nanoelectrospray, nanospray inlet).
    NanoEsi,
    /// 2048: Agilent Jet Stream, an electrospray source with heated sheath gas (6495C, Panorama
    /// 1965: pwiz writes nanoelectrospray, nanospray inlet).
    JetStream,
}

impl IonizationMode {
    /// Codes observed in the fixtures.
    pub fn from_code(code: i32) -> Option<Self> {
        match code {
            1 => Some(IonizationMode::MultiMode),
            2 => Some(IonizationMode::Ei),
            32 => Some(IonizationMode::Apci),
            64 => Some(IonizationMode::Esi),
            512 => Some(IonizationMode::NanoEsi),
            2048 => Some(IonizationMode::JetStream),
            _ => None,
        }
    }
}

/// MassHunter `IonPolarity` (MSScan.bin `IonPolarity`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IonPolarity {
    Positive,
    Negative,
}

impl IonPolarity {
    pub fn from_code(code: i32) -> Option<Self> {
        match code {
            0 => Some(IonPolarity::Positive),
            1 => Some(IonPolarity::Negative),
            _ => None,
        }
    }
}

/// MassHunter `MSStorageMode` of the acquisition.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MSStorageMode {
    Unspecified,
    Mixed,
    ProfileSpectrum,
    PeakDetectedSpectrum,
}

/// The modes [`create_instrument_configurations`] writes a configuration for, in its order.
pub fn configured_modes(ion_modes: &[IonizationMode]) -> Vec<IonizationMode> {
    // std::set<IonizationMode> iterates in enum order
    let mut modes = ion_modes.to_vec();
    modes.sort();
    modes.dedup();
    // pwiz sets CVID_Unknown terms on the source; a source without a known ionization is not
    // written (MultiMode: observed on RS080906_MMI_PIscan_CE35_250ms.d, which has no
    // componentList)
    modes.retain(|&mode| translate_as_ionization_type(mode).is_some());
    modes
}

/// `createInstrumentConfigurations(rawfile)`: one configuration per ionization mode.
pub fn create_instrument_configurations(
    device_type: DeviceType,
    ion_modes: &[IonizationMode],
) -> Result<Vec<InstrumentConfiguration>> {
    let mut configurations = Vec::new();
    for mode in configured_modes(ion_modes) {
        let ionization = translate_as_ionization_type(mode);
        let inlet = translate_as_inlet_type(mode);
        let (Some(ionization), Some(inlet)) = (ionization, inlet) else {
            continue;
        };
        let mut source = Component::new(ComponentType::Source, 1);
        source.set_cv(ionization);
        source.set_cv(inlet);
        let mut ic = InstrumentConfiguration::default();
        ic.component_list.push(source);
        let parts: &[(CVID, i32)] = match device_type {
            DeviceType::Quadrupole => &[(MS_quadrupole, 2), (MS_electron_multiplier, 3)],
            DeviceType::TimeOfFlight => &[
                (MS_time_of_flight, 2),
                (MS_multichannel_plate, 3),
                (MS_photomultiplier, 4),
            ],
            DeviceType::TandemQuadrupole => &[
                (MS_quadrupole, 2),
                (MS_quadrupole, 3),
                (MS_quadrupole, 4),
                (MS_electron_multiplier, 5),
            ],
            // observed on 3T3-L1_LD.d (G6549A)
            DeviceType::QuadrupoleTimeOfFlight => &[
                (MS_quadrupole, 2),
                (MS_quadrupole, 3),
                (MS_time_of_flight, 4),
                (MS_multichannel_plate, 5),
                (MS_photomultiplier, 6),
            ],
        };
        for &(cvid, order) in parts {
            ic.component_list.push(Component::from_cvid(cvid, order)?);
        }
        configurations.push(ic);
    }
    Ok(configurations)
}

/// `translateAsInstrumentModel`: always the generic Agilent term.
pub fn translate_as_instrument_model(_device_type: DeviceType) -> CVID {
    MS_Agilent_instrument_model
}

/// `translateAsSpectrumType`.
pub fn translate_as_spectrum_type(scan_type: MSScanType) -> CVID {
    match scan_type {
        MSScanType::Scan => MS_MS1_spectrum,
        MSScanType::ProductIon => MS_MSn_spectrum,
        MSScanType::SelectedIon => MS_SIM_spectrum,
        MSScanType::MultipleReaction => MS_SRM_spectrum,
        MSScanType::NeutralLoss => MS_constant_neutral_loss_spectrum,
    }
}

/// `translateAsActivationType`.
pub fn translate_as_activation_type(device_type: DeviceType) -> CVID {
    match device_type {
        DeviceType::Quadrupole
        | DeviceType::TandemQuadrupole
        | DeviceType::QuadrupoleTimeOfFlight => MS_beam_type_collision_induced_dissociation,
        // no collision cell, but this kind of activation is still possible
        DeviceType::TimeOfFlight => MS_in_source_collision_induced_dissociation,
    }
}

/// `translateAsPolarityType`.
pub fn translate_as_polarity_type(polarity: IonPolarity) -> CVID {
    match polarity {
        IonPolarity::Positive => MS_positive_scan,
        IonPolarity::Negative => MS_negative_scan,
    }
}

/// `translateAsIonizationType` (None = CVID_Unknown).
pub fn translate_as_ionization_type(mode: IonizationMode) -> Option<CVID> {
    match mode {
        IonizationMode::Ei => Some(MS_electron_ionization),
        IonizationMode::Apci => Some(MS_atmospheric_pressure_chemical_ionization),
        IonizationMode::Esi => Some(MS_microelectrospray),
        IonizationMode::NanoEsi | IonizationMode::JetStream => Some(MS_nanoelectrospray),
        IonizationMode::MultiMode => None,
    }
}

/// `translateAsInletType` (None = CVID_Unknown).
pub fn translate_as_inlet_type(mode: IonizationMode) -> Option<CVID> {
    match mode {
        IonizationMode::Ei | IonizationMode::Apci => Some(MS_direct_inlet),
        IonizationMode::Esi => Some(MS_electrospray_inlet),
        IonizationMode::NanoEsi | IonizationMode::JetStream => Some(MS_nanospray_inlet),
        IonizationMode::MultiMode => None,
    }
}

/// boost::spirit::karma `real_generator<double, nosci_policy>` with `precision() == 9` and
/// fixed notation (ChromatogramList_Agilent::createIndex), following the generator as ported in
/// rawbridge_msdata::model's lexical module: fraction rounded half up, trailing zeros dropped, ".0" kept.
pub fn nosci9(value: f64) -> String {
    let mut out = String::new();
    let mut n = value;
    let mut negative = false;
    if n.is_sign_negative() {
        n = -n;
        negative = true;
    }
    let precexp = 1e9_f64;
    let mut integer_part = n.trunc();
    let mut fractional_part = ((n - integer_part) * precexp + 0.5).floor();
    if fractional_part >= precexp {
        fractional_part = (fractional_part - precexp).floor();
        integer_part += 1.0;
    }
    let mut frac = fractional_part;
    let mut prec: u32 = 9;
    if frac != 0.0 {
        while prec != 0 && (frac % 10.0).floor() as i64 == 0 {
            frac = (frac / 10.0).floor();
            prec -= 1;
        }
    } else {
        prec = 0;
    }
    if negative && integer_part == 0.0 && frac == 0.0 {
        negative = false;
    }
    if negative {
        out.push('-');
    }
    out.push_str(&format!("{}", integer_part as i64));
    out.push('.');
    let frac_digits = format!("{}", frac as i64);
    for _ in frac_digits.len()..prec as usize {
        out.push('0');
    }
    out.push_str(&frac_digits);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nosci9_matches_oracle_ids() {
        // chromatogram ids of the oracle outputs (MRM Neg C5.d, GFb_4Scan_TimeSegs, Thyrxox)
        assert_eq!(nosci9(269.0), "269.0");
        assert_eq!(nosci9(196.0 - 0.004), "195.996");
        assert_eq!(nosci9(0.00005), "0.00005");
        assert_eq!(nosci9(f64::from(785.85_f32)), "785.849975586");
        assert_eq!(nosci9(813.1484375 - 0.004), "813.1444375");
        assert_eq!(nosci9(126.7998046875 - 0.004), "126.795804687");
        assert_eq!(nosci9(f64::from(126.8_f32) - 0.004), "126.796003052");
        assert_eq!(nosci9(4.504183333333333), "4.504183333");
        assert_eq!(nosci9(1.4986166666666667), "1.498616667");
    }
}
