// Ported from ProteoWizard pwiz/data/msdata/MSData.hpp and MSData.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! The mzML-shaped data model.
//!
//! pwiz counterpart: `pwiz/data/msdata/MSData.hpp` (`pwiz::msdata`). Field
//! names are pwiz's in snake_case, keeping the `_ptr`/`_ptrs` suffixes so
//! ported code maps one-to-one. Structs that derive from `ParamContainer` in
//! pwiz embed `params` and deref to it.

use crate::impl_param_container;
use crate::model::error::{Error, Result};
use crate::model::lists::{ChromatogramListPtr, SpectrumListPtr};
use crate::model::params::{CVParam, ParamContainer, ParamGroupPtr};
use rawbridge_cv::{
    CV, CVID, CVID_Unknown, MS_charge_state, MS_detector_type, MS_intensity_array,
    MS_ionization_type, MS_m_z, MS_m_z_array, MS_mass_analyzer_type, MS_peak_intensity,
    MS_scan_window_lower_limit, MS_scan_window_upper_limit, MS_selected_ion_m_z, MS_time_array,
    MS_wavelength_array, UO_nanometer, cv, cv_is_a, cv_term_info,
};
use std::fmt;
use std::sync::Arc;

/// Returns the default CV list: MS and UO. pwiz: `defaultCVList()`.
pub fn default_cv_list() -> Vec<CV> {
    vec![cv("MS").expect("MS cv"), cv("UO").expect("UO cv")]
}

/// Summary of the spectrum types in the file. pwiz: `FileContent`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileContent {
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

/// Description of a source file. pwiz: `SourceFile`.
#[derive(Clone, Debug, Default)]
pub struct SourceFile {
    /// Identifier (pwiz `id`).
    pub id: String,
    /// File name without location (pwiz `name`).
    pub name: String,
    /// URI-formatted location (pwiz `location`).
    pub location: String,
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

impl SourceFile {
    /// pwiz `SourceFile(id, name, location)`.
    pub fn new(
        id: impl Into<String>,
        name: impl Into<String>,
        location: impl Into<String>,
    ) -> Self {
        SourceFile {
            id: id.into(),
            name: name.into(),
            location: location.into(),
            params: ParamContainer::default(),
        }
    }

    /// pwiz `SourceFile::empty()`.
    pub fn empty(&self) -> bool {
        self.id.is_empty()
            && self.name.is_empty()
            && self.location.is_empty()
            && self.params.empty()
    }
}

/// Shared SourceFile reference. pwiz: `SourceFilePtr`.
pub type SourceFilePtr = Arc<SourceFile>;

/// Contact information. pwiz: `Contact`.
#[derive(Clone, Debug, Default)]
pub struct Contact {
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

/// File-level information. pwiz: `FileDescription`.
#[derive(Clone, Debug, Default)]
pub struct FileDescription {
    /// pwiz `fileContent`.
    pub file_content: FileContent,
    /// pwiz `sourceFilePtrs`.
    pub source_file_ptrs: Vec<SourceFilePtr>,
    /// pwiz `contacts`.
    pub contacts: Vec<Contact>,
}

impl FileDescription {
    /// pwiz `FileDescription::empty()`.
    pub fn empty(&self) -> bool {
        self.file_content.empty() && self.source_file_ptrs.is_empty() && self.contacts.is_empty()
    }
}

/// Sample description. pwiz: `Sample`.
#[derive(Clone, Debug, Default)]
pub struct Sample {
    /// pwiz `id`.
    pub id: String,
    /// pwiz `name`.
    pub name: String,
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

impl Sample {
    /// pwiz `Sample(id, name)`.
    pub fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Sample {
            id: id.into(),
            name: name.into(),
            params: ParamContainer::default(),
        }
    }

    /// pwiz `Sample::empty()`.
    pub fn empty(&self) -> bool {
        self.id.is_empty() && self.name.is_empty() && self.params.empty()
    }
}

/// Shared Sample reference. pwiz: `SamplePtr`.
pub type SamplePtr = Arc<Sample>;

/// Instrument component kind. pwiz: `enum ComponentType`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ComponentType {
    /// pwiz `ComponentType_Unknown` (-1).
    #[default]
    Unknown = -1,
    /// pwiz `ComponentType_Source`.
    Source = 0,
    /// pwiz `ComponentType_Analyzer`.
    Analyzer = 1,
    /// pwiz `ComponentType_Detector`.
    Detector = 2,
}

/// Source, analyzer or detector. pwiz: `Component`.
#[derive(Clone, Debug, Default)]
pub struct Component {
    /// pwiz `type`.
    pub type_: ComponentType,
    /// Order from source to detector (pwiz `order`).
    pub order: i32,
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

impl Component {
    /// pwiz `Component(ComponentType, int order)`.
    pub fn new(type_: ComponentType, order: i32) -> Self {
        Component {
            type_,
            order,
            params: ParamContainer::default(),
        }
    }

    /// pwiz `Component(CVID, int order)`: calls [`define`](Self::define).
    pub fn from_cvid(cvid: CVID, order: i32) -> Result<Self> {
        let mut c = Component::default();
        c.define(cvid, order)?;
        Ok(c)
    }

    /// Replaces the cvParams with `cvid` and sets the type from its is_a
    /// ancestry (ionization type, mass analyzer type, detector type).
    /// pwiz: `Component::define`.
    pub fn define(&mut self, cvid: CVID, order: i32) -> Result<()> {
        self.params.cv_params.clear();
        self.params.cv_params.push(CVParam::new(cvid));
        self.order = order;
        self.type_ = if cv_is_a(cvid, MS_ionization_type) {
            ComponentType::Source
        } else if cv_is_a(cvid, MS_mass_analyzer_type) {
            ComponentType::Analyzer
        } else if cv_is_a(cvid, MS_detector_type) {
            ComponentType::Detector
        } else {
            return Err(Error::Runtime(format!(
                "[Component::define] Error determining component type for term \"{}\"",
                cv_term_info(cvid).name
            )));
        };
        Ok(())
    }

    /// pwiz `Component::empty()`.
    pub fn empty(&self) -> bool {
        self.order == 0 && self.params.empty()
    }
}

/// Ordered instrument components. pwiz: `ComponentList` (a `std::vector<Component>`).
#[derive(Clone, Debug, Default)]
pub struct ComponentList(pub Vec<Component>);

impl std::ops::Deref for ComponentList {
    type Target = Vec<Component>;
    fn deref(&self) -> &Vec<Component> {
        &self.0
    }
}

impl std::ops::DerefMut for ComponentList {
    fn deref_mut(&mut self) -> &mut Vec<Component> {
        &mut self.0
    }
}

impl ComponentList {
    fn nth_of(&self, t: ComponentType, index: usize) -> std::result::Result<usize, usize> {
        let mut count = 0;
        for (i, c) in self.0.iter().enumerate() {
            if c.type_ == t {
                if count == index {
                    return Ok(i);
                }
                count += 1;
            }
        }
        Err(count)
    }

    fn component_err(kind: &str, plural: &str, index: usize, count: usize) -> Error {
        Error::OutOfRange(format!(
            "[ComponentList::{}] {} {} is out of range; only found {} {}",
            kind.to_lowercase(),
            kind,
            index,
            count,
            plural
        ))
    }

    /// The source with ordinal `index + 1`. pwiz: `ComponentList::source`.
    pub fn source(&self, index: usize) -> Result<&Component> {
        self.nth_of(ComponentType::Source, index)
            .map(|i| &self.0[i])
            .map_err(|n| Self::component_err("Source", "sources", index, n))
    }

    /// The analyzer with ordinal `index + 1`. pwiz: `ComponentList::analyzer`.
    pub fn analyzer(&self, index: usize) -> Result<&Component> {
        self.nth_of(ComponentType::Analyzer, index)
            .map(|i| &self.0[i])
            .map_err(|n| Self::component_err("Analyzer", "analyzers", index, n))
    }

    /// The detector with ordinal `index + 1`. pwiz: `ComponentList::detector`.
    pub fn detector(&self, index: usize) -> Result<&Component> {
        self.nth_of(ComponentType::Detector, index)
            .map(|i| &self.0[i])
            .map_err(|n| Self::component_err("Detector", "detectors", index, n))
    }

    /// Mutable [`source`](Self::source).
    pub fn source_mut(&mut self, index: usize) -> Result<&mut Component> {
        match self.nth_of(ComponentType::Source, index) {
            Ok(i) => Ok(&mut self.0[i]),
            Err(n) => Err(Self::component_err("Source", "sources", index, n)),
        }
    }

    /// Mutable [`analyzer`](Self::analyzer).
    pub fn analyzer_mut(&mut self, index: usize) -> Result<&mut Component> {
        match self.nth_of(ComponentType::Analyzer, index) {
            Ok(i) => Ok(&mut self.0[i]),
            Err(n) => Err(Self::component_err("Analyzer", "analyzers", index, n)),
        }
    }

    /// Mutable [`detector`](Self::detector).
    pub fn detector_mut(&mut self, index: usize) -> Result<&mut Component> {
        match self.nth_of(ComponentType::Detector, index) {
            Ok(i) => Ok(&mut self.0[i]),
            Err(n) => Err(Self::component_err("Detector", "detectors", index, n)),
        }
    }
}

/// A piece of software. pwiz: `Software`.
#[derive(Clone, Debug, Default)]
pub struct Software {
    /// pwiz `id`.
    pub id: String,
    /// pwiz `version`.
    pub version: String,
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

impl Software {
    /// pwiz `Software(id)`.
    pub fn new(id: impl Into<String>) -> Self {
        Software {
            id: id.into(),
            ..Default::default()
        }
    }

    /// pwiz `Software(id, param, version)`.
    pub fn with_param(id: impl Into<String>, param: CVParam, version: impl Into<String>) -> Self {
        let mut s = Software {
            id: id.into(),
            version: version.into(),
            params: ParamContainer::default(),
        };
        s.params.cv_params.push(param);
        s
    }

    /// pwiz `Software::empty()`.
    pub fn empty(&self) -> bool {
        self.id.is_empty() && self.version.is_empty() && self.params.empty()
    }
}

/// Shared Software reference. pwiz: `SoftwarePtr`.
pub type SoftwarePtr = Arc<Software>;

/// Target (inclusion list entry). pwiz: `Target`.
#[derive(Clone, Debug, Default)]
pub struct Target {
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

/// Acquisition settings. pwiz: `ScanSettings` (not a ParamContainer in pwiz).
#[derive(Clone, Debug, Default)]
pub struct ScanSettings {
    /// pwiz `id`.
    pub id: String,
    /// pwiz `sourceFilePtrs`.
    pub source_file_ptrs: Vec<SourceFilePtr>,
    /// pwiz `targets`.
    pub targets: Vec<Target>,
}

impl ScanSettings {
    /// pwiz `ScanSettings(id)`.
    pub fn new(id: impl Into<String>) -> Self {
        ScanSettings {
            id: id.into(),
            ..Default::default()
        }
    }

    /// pwiz `ScanSettings::empty()`.
    pub fn empty(&self) -> bool {
        self.id.is_empty() && self.source_file_ptrs.is_empty() && self.targets.is_empty()
    }
}

/// Shared ScanSettings reference. pwiz: `ScanSettingsPtr`.
pub type ScanSettingsPtr = Arc<ScanSettings>;

/// A hardware configuration. pwiz: `InstrumentConfiguration`.
#[derive(Clone, Debug, Default)]
pub struct InstrumentConfiguration {
    /// pwiz `id`.
    pub id: String,
    /// pwiz `componentList`.
    pub component_list: ComponentList,
    /// pwiz `softwarePtr`.
    pub software_ptr: Option<SoftwarePtr>,
    /// pwiz `scanSettingsPtr`.
    pub scan_settings_ptr: Option<ScanSettingsPtr>,
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

impl InstrumentConfiguration {
    /// pwiz `InstrumentConfiguration(id)`.
    pub fn new(id: impl Into<String>) -> Self {
        InstrumentConfiguration {
            id: id.into(),
            ..Default::default()
        }
    }

    /// pwiz `InstrumentConfiguration::empty()`.
    pub fn empty(&self) -> bool {
        self.id.is_empty()
            && self.component_list.is_empty()
            && self.software_ptr.as_ref().is_none_or(|s| s.empty())
            && self.params.empty()
    }
}

/// Shared InstrumentConfiguration reference. pwiz: `InstrumentConfigurationPtr`.
pub type InstrumentConfigurationPtr = Arc<InstrumentConfiguration>;

/// One processing step. pwiz: `ProcessingMethod`.
#[derive(Clone, Debug, Default)]
pub struct ProcessingMethod {
    /// pwiz `order`.
    pub order: i32,
    /// pwiz `softwarePtr`.
    pub software_ptr: Option<SoftwarePtr>,
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

impl ProcessingMethod {
    /// pwiz `ProcessingMethod::empty()`.
    pub fn empty(&self) -> bool {
        self.order == 0
            && self.software_ptr.as_ref().is_none_or(|s| s.empty())
            && self.params.empty()
    }
}

/// Shared ProcessingMethod reference. pwiz: `ProcessingMethodPtr`.
pub type ProcessingMethodPtr = Arc<ProcessingMethod>;

/// How software processed the data. pwiz: `DataProcessing`.
#[derive(Clone, Debug, Default)]
pub struct DataProcessing {
    /// pwiz `id`.
    pub id: String,
    /// pwiz `processingMethods`.
    pub processing_methods: Vec<ProcessingMethod>,
}

impl DataProcessing {
    /// pwiz `DataProcessing(id)`.
    pub fn new(id: impl Into<String>) -> Self {
        DataProcessing {
            id: id.into(),
            processing_methods: Vec::new(),
        }
    }

    /// pwiz `DataProcessing::empty()`.
    pub fn empty(&self) -> bool {
        self.id.is_empty() && self.processing_methods.is_empty()
    }
}

/// Shared DataProcessing reference. pwiz: `DataProcessingPtr`.
pub type DataProcessingPtr = Arc<DataProcessing>;

/// Isolation window. pwiz: `IsolationWindow`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IsolationWindow {
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

/// A selected precursor ion. pwiz: `SelectedIon`.
#[derive(Clone, Debug, Default)]
pub struct SelectedIon {
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

impl SelectedIon {
    /// pwiz `SelectedIon(double mz)`: selected ion m/z in m/z units.
    pub fn new(mz: f64) -> Self {
        let mut s = SelectedIon::default();
        s.set(MS_selected_ion_m_z, mz, MS_m_z);
        s
    }

    /// pwiz `SelectedIon(mz, intensity, intensityUnit)`.
    pub fn with_intensity(mz: f64, intensity: f64, intensity_unit: CVID) -> Self {
        let mut s = SelectedIon::new(mz);
        s.set(MS_peak_intensity, intensity, intensity_unit);
        s
    }

    /// pwiz `SelectedIon(mz, chargeState)`.
    pub fn with_charge(mz: f64, charge_state: i32) -> Self {
        let mut s = SelectedIon::new(mz);
        s.set(MS_charge_state, charge_state.to_string(), CVID_Unknown);
        s
    }

    /// pwiz `SelectedIon(mz, intensity, chargeState, intensityUnit)`.
    pub fn with_intensity_and_charge(
        mz: f64,
        intensity: f64,
        charge_state: i32,
        intensity_unit: CVID,
    ) -> Self {
        let mut s = SelectedIon::with_intensity(mz, intensity, intensity_unit);
        s.set(MS_charge_state, charge_state.to_string(), CVID_Unknown);
        s
    }
}

/// Activation type and energy. pwiz: `Activation`.
#[derive(Clone, Debug, Default)]
pub struct Activation {
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

/// Precursor selection and activation. pwiz: `Precursor`.
#[derive(Clone, Debug, Default)]
pub struct Precursor {
    /// External source file of the precursor spectrum (pwiz `sourceFilePtr`).
    pub source_file_ptr: Option<SourceFilePtr>,
    /// pwiz `externalSpectrumID`.
    pub external_spectrum_id: String,
    /// pwiz `spectrumID`.
    pub spectrum_id: String,
    /// pwiz `isolationWindow`.
    pub isolation_window: IsolationWindow,
    /// pwiz `selectedIons`.
    pub selected_ions: Vec<SelectedIon>,
    /// pwiz `activation`.
    pub activation: Activation,
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

impl Precursor {
    /// pwiz `Precursor(double mz)`.
    pub fn new(mz: f64) -> Self {
        Precursor {
            selected_ions: vec![SelectedIon::new(mz)],
            ..Default::default()
        }
    }

    /// pwiz `Precursor(mz, intensity, intensityUnit)`.
    pub fn with_intensity(mz: f64, intensity: f64, intensity_unit: CVID) -> Self {
        Precursor {
            selected_ions: vec![SelectedIon::with_intensity(mz, intensity, intensity_unit)],
            ..Default::default()
        }
    }

    /// pwiz `Precursor(mz, chargeState)`.
    pub fn with_charge(mz: f64, charge_state: i32) -> Self {
        Precursor {
            selected_ions: vec![SelectedIon::with_charge(mz, charge_state)],
            ..Default::default()
        }
    }

    /// pwiz `Precursor(mz, intensity, chargeState, intensityUnit)`.
    pub fn with_intensity_and_charge(
        mz: f64,
        intensity: f64,
        charge_state: i32,
        intensity_unit: CVID,
    ) -> Self {
        Precursor {
            selected_ions: vec![SelectedIon::with_intensity_and_charge(
                mz,
                intensity,
                charge_state,
                intensity_unit,
            )],
            ..Default::default()
        }
    }

    /// pwiz `Precursor::empty()` (note: pwiz ignores `externalSpectrumID`).
    pub fn empty(&self) -> bool {
        self.source_file_ptr.as_ref().is_none_or(|s| s.empty())
            && self.spectrum_id.is_empty()
            && self.isolation_window.empty()
            && self.selected_ions.is_empty()
            && self.activation.empty()
            && self.params.empty()
    }
}

/// Product ion information. pwiz: `Product`.
#[derive(Clone, Debug, Default)]
pub struct Product {
    /// pwiz `isolationWindow`.
    pub isolation_window: IsolationWindow,
}

impl Product {
    /// pwiz `Product::empty()`.
    pub fn empty(&self) -> bool {
        self.isolation_window.empty()
    }
}

impl PartialEq for Product {
    /// pwiz `Product::operator==`: isolation windows equal.
    fn eq(&self, that: &Self) -> bool {
        self.isolation_window == that.isolation_window
    }
}

/// Scan window. pwiz: `ScanWindow`.
#[derive(Clone, Debug, Default)]
pub struct ScanWindow {
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

impl ScanWindow {
    /// pwiz `ScanWindow(low, high, unit)`.
    pub fn new(low: f64, high: f64, unit: CVID) -> Self {
        let mut w = ScanWindow::default();
        w.set(MS_scan_window_lower_limit, low, unit);
        w.set(MS_scan_window_upper_limit, high, unit);
        w
    }
}

/// One scan underlying a spectrum. pwiz: `Scan`.
#[derive(Clone, Debug, Default)]
pub struct Scan {
    /// pwiz `sourceFilePtr`.
    pub source_file_ptr: Option<SourceFilePtr>,
    /// pwiz `externalSpectrumID`.
    pub external_spectrum_id: String,
    /// pwiz `spectrumID`.
    pub spectrum_id: String,
    /// pwiz `instrumentConfigurationPtr`.
    pub instrument_configuration_ptr: Option<InstrumentConfigurationPtr>,
    /// pwiz `scanWindows`.
    pub scan_windows: Vec<ScanWindow>,
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

impl Scan {
    /// pwiz `Scan::empty()` (pwiz ignores the source file and spectrum id fields).
    pub fn empty(&self) -> bool {
        self.instrument_configuration_ptr
            .as_ref()
            .is_none_or(|i| i.empty())
            && self.scan_windows.is_empty()
            && self.params.empty()
    }
}

/// Scans of a spectrum. pwiz: `ScanList`.
#[derive(Clone, Debug, Default)]
pub struct ScanList {
    /// pwiz `scans`.
    pub scans: Vec<Scan>,
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

impl ScanList {
    /// pwiz `ScanList::empty()`.
    pub fn empty(&self) -> bool {
        self.scans.is_empty() && self.params.empty()
    }
}

/// A binary data array of doubles. pwiz: `BinaryDataArray` (`value_type = double`).
#[derive(Clone, Debug, Default)]
pub struct BinaryDataArray {
    /// pwiz `dataProcessingPtr`.
    pub data_processing_ptr: Option<DataProcessingPtr>,
    /// pwiz `data` (`BinaryData<double>`).
    pub data: Vec<f64>,
    /// Inherited ParamContainer (array type, units, compression terms).
    pub params: ParamContainer,
}

impl BinaryDataArray {
    /// pwiz `BinaryDataArray::empty()`.
    pub fn empty(&self) -> bool {
        self.data_processing_ptr.as_ref().is_none_or(|d| d.empty())
            && self.data.is_empty()
            && self.params.empty()
    }
}

/// Shared BinaryDataArray. pwiz: `BinaryDataArrayPtr`; mutate with `Arc::make_mut`.
pub type BinaryDataArrayPtr = Arc<BinaryDataArray>;

/// A binary data array of 64-bit integers. pwiz: `IntegerDataArray` (`value_type = int64_t`).
///
/// pwiz 3.0.26121 has no string data arrays; only double and int64 arrays.
#[derive(Clone, Debug, Default)]
pub struct IntegerDataArray {
    /// pwiz `dataProcessingPtr`.
    pub data_processing_ptr: Option<DataProcessingPtr>,
    /// pwiz `data` (`BinaryData<int64_t>`).
    pub data: Vec<i64>,
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

impl IntegerDataArray {
    /// pwiz `IntegerDataArray::empty()`.
    pub fn empty(&self) -> bool {
        self.data_processing_ptr.as_ref().is_none_or(|d| d.empty())
            && self.data.is_empty()
            && self.params.empty()
    }
}

/// Shared IntegerDataArray. pwiz: `IntegerDataArrayPtr`.
pub type IntegerDataArrayPtr = Arc<IntegerDataArray>;

/// An (m/z, intensity) point. pwiz: `MZIntensityPair` (packed, two doubles).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MZIntensityPair {
    /// pwiz `mz`.
    pub mz: f64,
    /// pwiz `intensity`.
    pub intensity: f64,
}

impl MZIntensityPair {
    /// pwiz `MZIntensityPair(mz, intensity)`.
    pub fn new(mz: f64, intensity: f64) -> Self {
        MZIntensityPair { mz, intensity }
    }
}

impl fmt::Display for MZIntensityPair {
    /// pwiz `operator<<`: `(mz,intensity)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({},{})", self.mz, self.intensity)
    }
}

/// A (time, intensity) point. pwiz: `TimeIntensityPair`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TimeIntensityPair {
    /// pwiz `time`.
    pub time: f64,
    /// pwiz `intensity`.
    pub intensity: f64,
}

impl TimeIntensityPair {
    /// pwiz `TimeIntensityPair(time, intensity)`.
    pub fn new(time: f64, intensity: f64) -> Self {
        TimeIntensityPair { time, intensity }
    }
}

impl fmt::Display for TimeIntensityPair {
    /// pwiz `operator<<`: `(time,intensity)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "({},{})", self.time, self.intensity)
    }
}

/// "No index" marker. pwiz: `IDENTITY_INDEX_NONE` (`(size_t)-1`).
pub const IDENTITY_INDEX_NONE: usize = usize::MAX;

/// Identifying information for a spectrum. pwiz: `SpectrumIdentity`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SpectrumIdentity {
    /// Zero-based index in the SpectrumList (pwiz `index`).
    pub index: usize,
    /// Native ID (pwiz `id`).
    pub id: String,
    /// MALDI spot (pwiz `spotID`).
    pub spot_id: String,
    /// Position in a backing file, -1 if none (pwiz `sourceFilePosition`).
    pub source_file_position: i64,
}

impl Default for SpectrumIdentity {
    fn default() -> Self {
        SpectrumIdentity {
            index: IDENTITY_INDEX_NONE,
            id: String::new(),
            spot_id: String::new(),
            source_file_position: -1,
        }
    }
}

/// Identifying information for a chromatogram. pwiz: `ChromatogramIdentity`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChromatogramIdentity {
    /// pwiz `index`.
    pub index: usize,
    /// pwiz `id`.
    pub id: String,
    /// pwiz `sourceFilePosition`.
    pub source_file_position: i64,
}

impl Default for ChromatogramIdentity {
    fn default() -> Self {
        ChromatogramIdentity {
            index: IDENTITY_INDEX_NONE,
            id: String::new(),
            source_file_position: -1,
        }
    }
}

/// A mass spectrum. pwiz: `Spectrum` (derives `SpectrumIdentity` and `ParamContainer`).
///
/// The identity is embedded as `identity` (so lists can hand out
/// `&SpectrumIdentity`), the params as `params` (deref target).
#[derive(Clone, Debug, Default)]
pub struct Spectrum {
    /// Inherited SpectrumIdentity (`index`, `id`, `spot_id`, `source_file_position`).
    pub identity: SpectrumIdentity,
    /// pwiz `defaultArrayLength`.
    pub default_array_length: usize,
    /// pwiz `dataProcessingPtr`.
    pub data_processing_ptr: Option<DataProcessingPtr>,
    /// pwiz `sourceFilePtr`.
    pub source_file_ptr: Option<SourceFilePtr>,
    /// pwiz `scanList`.
    pub scan_list: ScanList,
    /// pwiz `precursors`.
    pub precursors: Vec<Precursor>,
    /// pwiz `products`.
    pub products: Vec<Product>,
    /// pwiz `binaryDataArrayPtrs`.
    pub binary_data_array_ptrs: Vec<BinaryDataArrayPtr>,
    /// pwiz `integerDataArrayPtrs`.
    pub integer_data_array_ptrs: Vec<IntegerDataArrayPtr>,
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

/// Shared spectrum. pwiz: `SpectrumPtr`. Lists may return a pointer they keep;
/// mutate a returned spectrum with `Arc::make_mut`, which copies only if shared.
pub type SpectrumPtr = Arc<Spectrum>;

/// pwiz anonymous `getMZIntensityArrays`: indexes of the first m/z (or
/// wavelength) array and the first intensity array.
fn mz_intensity_arrays(ptrs: &[BinaryDataArrayPtr]) -> (Option<usize>, Option<usize>) {
    let mut mz = None;
    let mut intensity = None;
    for (i, a) in ptrs.iter().enumerate() {
        if (a.has_cv_param(MS_m_z_array) || a.has_cv_param(MS_wavelength_array)) && mz.is_none() {
            mz = Some(i);
        }
        if a.has_cv_param(MS_intensity_array) && intensity.is_none() {
            intensity = Some(i);
        }
    }
    (mz, intensity)
}

fn new_array(array_type: CVID, units: CVID) -> BinaryDataArrayPtr {
    let mut a = BinaryDataArray::default();
    let mut p = CVParam::new(array_type);
    p.units = units;
    a.params.cv_params.push(p);
    Arc::new(a)
}

impl Spectrum {
    /// Native ID (shorthand for `identity.id`).
    pub fn id(&self) -> &str {
        &self.identity.id
    }

    /// Index (shorthand for `identity.index`).
    pub fn index(&self) -> usize {
        self.identity.index
    }

    /// pwiz `Spectrum::empty()`.
    pub fn empty(&self) -> bool {
        self.identity.index == IDENTITY_INDEX_NONE
            && self.identity.id.is_empty()
            && self.default_array_length == 0
            && self.data_processing_ptr.as_ref().is_none_or(|d| d.empty())
            && self.source_file_ptr.as_ref().is_none_or(|s| s.empty())
            && self.scan_list.empty()
            && self.precursors.is_empty()
            && self.products.is_empty()
            && self.binary_data_array_ptrs.is_empty()
            && self.integer_data_array_ptrs.is_empty()
            && self.params.empty()
    }

    /// True iff the first binary or integer array has data. pwiz: `hasBinaryData()`.
    pub fn has_binary_data(&self) -> bool {
        self.binary_data_array_ptrs
            .first()
            .is_some_and(|a| !a.data.is_empty())
            || self
                .integer_data_array_ptrs
                .first()
                .is_some_and(|a| !a.data.is_empty())
    }

    /// Copies m/z and intensity arrays into `output`. If either array is
    /// missing, `output` is left untouched (pwiz behaviour).
    /// pwiz: `getMZIntensityPairs(vector<MZIntensityPair>&)`.
    pub fn get_mz_intensity_pairs(&self, output: &mut Vec<MZIntensityPair>) -> Result<()> {
        let (Some(m), Some(i)) = mz_intensity_arrays(&self.binary_data_array_ptrs) else {
            return Ok(());
        };
        let (mz, inten) = (
            &self.binary_data_array_ptrs[m].data,
            &self.binary_data_array_ptrs[i].data,
        );
        if mz.len() != inten.len() {
            return Err(Error::runtime(
                "[MSData::Spectrum::getMZIntensityPairs()] Sizes do not match.",
            ));
        }
        output.clear();
        output.extend(
            mz.iter()
                .zip(inten)
                .map(|(&mz, &intensity)| MZIntensityPair { mz, intensity }),
        );
        Ok(())
    }

    /// Copies into a caller buffer of exactly `expected_size` pairs.
    /// pwiz: `getMZIntensityPairs(MZIntensityPair*, size_t)`.
    pub fn get_mz_intensity_pairs_into(
        &self,
        output: &mut [MZIntensityPair],
        expected_size: usize,
    ) -> Result<()> {
        let (Some(m), Some(i)) = mz_intensity_arrays(&self.binary_data_array_ptrs) else {
            return Ok(());
        };
        let (mz, inten) = (
            &self.binary_data_array_ptrs[m].data,
            &self.binary_data_array_ptrs[i].data,
        );
        if mz.len() != expected_size {
            return Err(Error::runtime(
                "[MSData::Spectrum::getMZIntensityPairs()] m/z array invalid size.",
            ));
        }
        if inten.len() != expected_size {
            return Err(Error::runtime(
                "[MSData::Spectrum::getMZIntensityPairs()] Intensity array invalid size.",
            ));
        }
        if output.len() < expected_size {
            return Err(Error::runtime(
                "[MSData::Spectrum::getMZIntensityPairs()] Null output buffer.",
            ));
        }
        for k in 0..expected_size {
            output[k] = MZIntensityPair {
                mz: mz[k],
                intensity: inten[k],
            };
        }
        Ok(())
    }

    /// First array with exactly (or, if `allow_child_term`, a child of) `array_type`.
    /// pwiz: `getArrayByCVID`.
    pub fn get_array_by_cvid(
        &self,
        array_type: CVID,
        allow_child_term: bool,
    ) -> Option<BinaryDataArrayPtr> {
        self.binary_data_array_ptrs
            .iter()
            .find(|a| {
                if allow_child_term {
                    a.has_cv_param_child(array_type)
                } else {
                    a.has_cv_param(array_type)
                }
            })
            .cloned()
    }

    /// First m/z (or wavelength) array. pwiz: `getMZArray()`.
    pub fn get_mz_array(&self) -> Option<BinaryDataArrayPtr> {
        self.binary_data_array_ptrs
            .iter()
            .find(|a| a.has_cv_param(MS_m_z_array) || a.has_cv_param(MS_wavelength_array))
            .cloned()
    }

    /// First intensity array. pwiz: `getIntensityArray()`.
    pub fn get_intensity_array(&self) -> Option<BinaryDataArrayPtr> {
        self.get_array_by_cvid(MS_intensity_array, false)
    }

    /// Sets m/z and intensity arrays from pairs, creating the arrays if missing.
    /// pwiz: `setMZIntensityPairs(const vector<MZIntensityPair>&, CVID)`.
    pub fn set_mz_intensity_pairs(&mut self, input: &[MZIntensityPair], intensity_units: CVID) {
        if input.is_empty() {
            // pwiz routes an empty vector through setMZIntensityArrays
            self.set_mz_intensity_arrays(&[], &[], intensity_units)
                .expect("equal sizes");
            return;
        }
        let (m, i) = self.ensure_mz_intensity(MS_m_z_array, MS_m_z, intensity_units);
        Arc::make_mut(&mut self.binary_data_array_ptrs[m]).data =
            input.iter().map(|p| p.mz).collect();
        Arc::make_mut(&mut self.binary_data_array_ptrs[i]).data =
            input.iter().map(|p| p.intensity).collect();
        self.default_array_length = input.len();
    }

    fn ensure_mz_intensity(
        &mut self,
        mz_type: CVID,
        mz_units: CVID,
        intensity_units: CVID,
    ) -> (usize, usize) {
        let (m, i) = mz_intensity_arrays(&self.binary_data_array_ptrs);
        let m = m.unwrap_or_else(|| {
            self.binary_data_array_ptrs
                .push(new_array(mz_type, mz_units));
            self.binary_data_array_ptrs.len() - 1
        });
        let i = i.unwrap_or_else(|| {
            self.binary_data_array_ptrs
                .push(new_array(MS_intensity_array, intensity_units));
            self.binary_data_array_ptrs.len() - 1
        });
        (m, i)
    }

    /// Sets m/z and intensity arrays (equal sizes required).
    /// pwiz: `setMZIntensityArrays`.
    pub fn set_mz_intensity_arrays(
        &mut self,
        mz_array: &[f64],
        intensity_array: &[f64],
        intensity_units: CVID,
    ) -> Result<()> {
        if mz_array.len() != intensity_array.len() {
            return Err(Error::runtime(
                "[MSData::Spectrum::setMZIntensityArrays()] Sizes do not match.",
            ));
        }
        let (m, i) = self.ensure_mz_intensity(MS_m_z_array, MS_m_z, intensity_units);
        self.default_array_length = mz_array.len();
        Arc::make_mut(&mut self.binary_data_array_ptrs[m]).data = mz_array.to_vec();
        Arc::make_mut(&mut self.binary_data_array_ptrs[i]).data = intensity_array.to_vec();
        Ok(())
    }

    /// Swaps vectors into the m/z and intensity arrays (callers get the old
    /// contents back). A new m/z array is a wavelength array when `mz_units`
    /// is nanometer. pwiz: `swapMZIntensityArrays` (pass `MS_m_z` for pwiz's default `mzUnits`).
    pub fn swap_mz_intensity_arrays(
        &mut self,
        mz_array: &mut Vec<f64>,
        intensity_array: &mut Vec<f64>,
        intensity_units: CVID,
        mz_units: CVID,
    ) -> Result<()> {
        if mz_array.len() != intensity_array.len() {
            return Err(Error::runtime(
                "[MSData::Spectrum::swapMZIntensityArrays()] Sizes do not match.",
            ));
        }
        let mz_type = if mz_units == UO_nanometer {
            MS_wavelength_array
        } else {
            MS_m_z_array
        };
        let (m, i) = self.ensure_mz_intensity(mz_type, mz_units, intensity_units);
        self.default_array_length = mz_array.len();
        std::mem::swap(
            &mut Arc::make_mut(&mut self.binary_data_array_ptrs[m]).data,
            mz_array,
        );
        std::mem::swap(
            &mut Arc::make_mut(&mut self.binary_data_array_ptrs[i]).data,
            intensity_array,
        );
        Ok(())
    }
}

/// A chromatogram. pwiz: `Chromatogram`.
#[derive(Clone, Debug, Default)]
pub struct Chromatogram {
    /// Inherited ChromatogramIdentity.
    pub identity: ChromatogramIdentity,
    /// pwiz `defaultArrayLength`.
    pub default_array_length: usize,
    /// pwiz `dataProcessingPtr`.
    pub data_processing_ptr: Option<DataProcessingPtr>,
    /// Q1 settings (pwiz `precursor`).
    pub precursor: Precursor,
    /// Q3 settings (pwiz `product`).
    pub product: Product,
    /// pwiz `binaryDataArrayPtrs`.
    pub binary_data_array_ptrs: Vec<BinaryDataArrayPtr>,
    /// pwiz `integerDataArrayPtrs`.
    pub integer_data_array_ptrs: Vec<IntegerDataArrayPtr>,
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

/// Shared chromatogram. pwiz: `ChromatogramPtr`.
pub type ChromatogramPtr = Arc<Chromatogram>;

fn time_intensity_arrays(ptrs: &[BinaryDataArrayPtr]) -> (Option<usize>, Option<usize>) {
    let mut t = None;
    let mut i = None;
    for (k, a) in ptrs.iter().enumerate() {
        if a.has_cv_param(MS_time_array) && t.is_none() {
            t = Some(k);
        }
        if a.has_cv_param(MS_intensity_array) && i.is_none() {
            i = Some(k);
        }
    }
    (t, i)
}

impl Chromatogram {
    /// Native ID (shorthand for `identity.id`).
    pub fn id(&self) -> &str {
        &self.identity.id
    }

    /// pwiz `Chromatogram::empty()`.
    pub fn empty(&self) -> bool {
        self.identity.index == IDENTITY_INDEX_NONE
            && self.identity.id.is_empty()
            && self.default_array_length == 0
            && self.data_processing_ptr.as_ref().is_none_or(|d| d.empty())
            && self.precursor.empty()
            && self.product.empty()
            && self.binary_data_array_ptrs.is_empty()
            && self.integer_data_array_ptrs.is_empty()
            && self.params.empty()
    }

    /// Copies `defaultArrayLength` time/intensity pairs into `output`.
    /// pwiz: `getTimeIntensityPairs(vector<TimeIntensityPair>&)` (pwiz reads
    /// out of bounds if the arrays are missing or short; this returns an error).
    pub fn get_time_intensity_pairs(&self, output: &mut Vec<TimeIntensityPair>) -> Result<()> {
        output.clear();
        output.resize(self.default_array_length, TimeIntensityPair::default());
        let n = output.len();
        self.get_time_intensity_pairs_into(output, n)
    }

    /// Copies into a caller buffer. pwiz: `getTimeIntensityPairs(TimeIntensityPair*, size_t)`.
    pub fn get_time_intensity_pairs_into(
        &self,
        output: &mut [TimeIntensityPair],
        expected_size: usize,
    ) -> Result<()> {
        if expected_size == 0 {
            return Ok(());
        }
        let (Some(t), Some(i)) = time_intensity_arrays(&self.binary_data_array_ptrs) else {
            return Err(Error::runtime(
                "[MSData::Chromatogram::getTimeIntensityPairs()] Missing time or intensity array.",
            ));
        };
        let (time, inten) = (
            &self.binary_data_array_ptrs[t].data,
            &self.binary_data_array_ptrs[i].data,
        );
        if output.len() < expected_size || time.len() < expected_size || inten.len() < expected_size
        {
            return Err(Error::runtime(
                "[MSData::Chromatogram::getTimeIntensityPairs()] Null output buffer.",
            ));
        }
        for k in 0..expected_size {
            output[k] = TimeIntensityPair {
                time: time[k],
                intensity: inten[k],
            };
        }
        Ok(())
    }

    /// First time array. pwiz: `getTimeArray()`.
    pub fn get_time_array(&self) -> Option<BinaryDataArrayPtr> {
        self.binary_data_array_ptrs
            .iter()
            .find(|a| a.has_cv_param(MS_time_array))
            .cloned()
    }

    /// First intensity array. pwiz: `getIntensityArray()`.
    pub fn get_intensity_array(&self) -> Option<BinaryDataArrayPtr> {
        self.binary_data_array_ptrs
            .iter()
            .find(|a| a.has_cv_param(MS_intensity_array))
            .cloned()
    }

    /// Replaces all binary arrays with a time and an intensity array.
    /// pwiz: `setTimeIntensityPairs(const vector<TimeIntensityPair>&, ...)`,
    /// which does nothing for an empty input.
    pub fn set_time_intensity_pairs(
        &mut self,
        input: &[TimeIntensityPair],
        time_units: CVID,
        intensity_units: CVID,
    ) {
        if input.is_empty() {
            return;
        }
        let mut t = BinaryDataArray::default();
        let mut i = BinaryDataArray::default();
        t.params.cv_params.push(CVParam {
            cvid: MS_time_array,
            value: String::new(),
            units: time_units,
        });
        i.params.cv_params.push(CVParam {
            cvid: MS_intensity_array,
            value: String::new(),
            units: intensity_units,
        });
        t.data = input.iter().map(|p| p.time).collect();
        i.data = input.iter().map(|p| p.intensity).collect();
        self.binary_data_array_ptrs = vec![Arc::new(t), Arc::new(i)];
        self.default_array_length = input.len();
    }

    /// Sets time and intensity arrays (equal sizes required), creating them if
    /// missing. pwiz: `setTimeIntensityArrays`.
    pub fn set_time_intensity_arrays(
        &mut self,
        time_array: &[f64],
        intensity_array: &[f64],
        time_units: CVID,
        intensity_units: CVID,
    ) -> Result<()> {
        if time_array.len() != intensity_array.len() {
            return Err(Error::runtime(
                "[MSData::Chromatogram::setTimeIntensityArrays()] Sizes do not match.",
            ));
        }
        let (t, i) = time_intensity_arrays(&self.binary_data_array_ptrs);
        let t = t.unwrap_or_else(|| {
            self.binary_data_array_ptrs
                .push(new_array(MS_time_array, time_units));
            self.binary_data_array_ptrs.len() - 1
        });
        let i = i.unwrap_or_else(|| {
            self.binary_data_array_ptrs
                .push(new_array(MS_intensity_array, intensity_units));
            self.binary_data_array_ptrs.len() - 1
        });
        self.default_array_length = time_array.len();
        Arc::make_mut(&mut self.binary_data_array_ptrs[t]).data = time_array.to_vec();
        Arc::make_mut(&mut self.binary_data_array_ptrs[i]).data = intensity_array.to_vec();
        Ok(())
    }
}

/// List of indexes. pwiz: `IndexList`.
pub type IndexList = Vec<usize>;

/// How much of a spectrum/chromatogram a list must fill in. pwiz: `enum DetailLevel`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum DetailLevel {
    /// pwiz `DetailLevel_InstantMetadata`.
    #[default]
    InstantMetadata,
    /// pwiz `DetailLevel_FastMetadata`.
    FastMetadata,
    /// pwiz `DetailLevel_FullMetadata`.
    FullMetadata,
    /// pwiz `DetailLevel_FullData`.
    FullData,
}

/// A run. pwiz: `Run` (not copyable in pwiz; not `Clone` here).
#[derive(Default)]
pub struct Run {
    /// pwiz `id`.
    pub id: String,
    /// pwiz `defaultInstrumentConfigurationPtr`.
    pub default_instrument_configuration_ptr: Option<InstrumentConfigurationPtr>,
    /// pwiz `samplePtr`.
    pub sample_ptr: Option<SamplePtr>,
    /// Start time stamp, kept as the source text (pwiz `startTimeStamp`).
    pub start_time_stamp: String,
    /// pwiz `defaultSourceFilePtr`.
    pub default_source_file_ptr: Option<SourceFilePtr>,
    /// pwiz `spectrumListPtr`.
    pub spectrum_list_ptr: Option<SpectrumListPtr>,
    /// pwiz `chromatogramListPtr`.
    pub chromatogram_list_ptr: Option<ChromatogramListPtr>,
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

impl Run {
    /// pwiz `Run::empty()`.
    pub fn empty(&self) -> bool {
        self.id.is_empty()
            && self
                .default_instrument_configuration_ptr
                .as_ref()
                .is_none_or(|i| i.empty())
            && self.sample_ptr.as_ref().is_none_or(|s| s.empty())
            && self.start_time_stamp.is_empty()
            && self
                .default_source_file_ptr
                .as_ref()
                .is_none_or(|s| s.empty())
            && self.spectrum_list_ptr.as_ref().is_none_or(|l| l.empty())
            && self
                .chromatogram_list_ptr
                .as_ref()
                .is_none_or(|l| l.empty())
            && self.params.empty()
    }
}

impl fmt::Debug for Run {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Run")
            .field("id", &self.id)
            .field(
                "default_instrument_configuration_ptr",
                &self
                    .default_instrument_configuration_ptr
                    .as_ref()
                    .map(|i| &i.id),
            )
            .field("sample_ptr", &self.sample_ptr.as_ref().map(|s| &s.id))
            .field("start_time_stamp", &self.start_time_stamp)
            .field(
                "default_source_file_ptr",
                &self.default_source_file_ptr.as_ref().map(|s| &s.id),
            )
            .field(
                "spectrum_list_ptr.size",
                &self.spectrum_list_ptr.as_ref().map(|l| l.size()),
            )
            .field(
                "chromatogram_list_ptr.size",
                &self.chromatogram_list_ptr.as_ref().map(|l| l.size()),
            )
            .field("params", &self.params)
            .finish()
    }
}

/// Root object (the mzML element). pwiz: `MSData` (not copyable; not `Clone`).
pub struct MSData {
    /// pwiz `accession`.
    pub accession: String,
    /// pwiz `id`.
    pub id: String,
    /// pwiz `cvs`.
    pub cvs: Vec<CV>,
    /// pwiz `fileDescription`.
    pub file_description: FileDescription,
    /// pwiz `paramGroupPtrs`.
    pub param_group_ptrs: Vec<ParamGroupPtr>,
    /// pwiz `samplePtrs`.
    pub sample_ptrs: Vec<SamplePtr>,
    /// pwiz `softwarePtrs`.
    pub software_ptrs: Vec<SoftwarePtr>,
    /// pwiz `scanSettingsPtrs`.
    pub scan_settings_ptrs: Vec<ScanSettingsPtr>,
    /// pwiz `instrumentConfigurationPtrs`.
    pub instrument_configuration_ptrs: Vec<InstrumentConfigurationPtr>,
    /// pwiz `dataProcessingPtrs`.
    pub data_processing_ptrs: Vec<DataProcessingPtr>,
    /// pwiz `run`.
    pub run: Run,
    version: String,
    n_filters_applied: i32,
}

impl Default for MSData {
    fn default() -> Self {
        Self::new()
    }
}

impl MSData {
    /// pwiz `MSData()`: version "1.1.0", no filters applied.
    pub fn new() -> Self {
        MSData {
            accession: String::new(),
            id: String::new(),
            cvs: Vec::new(),
            file_description: FileDescription::default(),
            param_group_ptrs: Vec::new(),
            sample_ptrs: Vec::new(),
            software_ptrs: Vec::new(),
            scan_settings_ptrs: Vec::new(),
            instrument_configuration_ptrs: Vec::new(),
            data_processing_ptrs: Vec::new(),
            run: Run::default(),
            version: "1.1.0".to_string(),
            n_filters_applied: 0,
        }
    }

    /// pwiz `MSData::empty()`.
    pub fn empty(&self) -> bool {
        self.accession.is_empty()
            && self.id.is_empty()
            && self.cvs.is_empty()
            && self.file_description.empty()
            && self.param_group_ptrs.is_empty()
            && self.sample_ptrs.is_empty()
            && self.software_ptrs.is_empty()
            && self.scan_settings_ptrs.is_empty()
            && self.instrument_configuration_ptrs.is_empty()
            && self.data_processing_ptrs.is_empty()
            && self.run.empty()
    }

    /// mzML schema version: "1.1.0" for programmatic documents, else the
    /// version read from the file. pwiz: `MSData::version()`.
    pub fn version(&self) -> &str {
        &self.version
    }

    /// Sets the schema version read from a file (pwiz's `IO::HandlerMSData` friend access).
    pub fn set_version(&mut self, version: impl Into<String>) {
        self.version = version.into();
    }

    /// Records that a filter was applied. pwiz: `filterApplied()`.
    pub fn filter_applied(&mut self) {
        self.n_filters_applied += 1;
    }

    /// pwiz `countFiltersApplied()`.
    pub fn count_filters_applied(&self) -> i32 {
        self.n_filters_applied
    }

    /// `dataProcessingPtrs` plus the spectrum and chromatogram lists' data
    /// processing when their ids are not already present.
    /// pwiz: `allDataProcessingPtrs()`.
    pub fn all_data_processing_ptrs(&self) -> Vec<DataProcessingPtr> {
        let mut result = self.data_processing_ptrs.clone();
        if let Some(sl) = &self.run.spectrum_list_ptr
            && let Some(dp) = sl.data_processing_ptr()
            && !result.iter().any(|d| d.id == dp.id)
        {
            result.push(dp);
        }
        if let Some(cl) = &self.run.chromatogram_list_ptr
            && let Some(dp) = cl.data_processing_ptr()
            && !result.iter().any(|d| d.id == dp.id)
        {
            result.push(dp);
        }
        result
    }
}

fn find_mut<'a, T: Clone>(
    list: &'a mut [Arc<T>],
    id: &str,
    get_id: impl Fn(&T) -> &str,
) -> Option<&'a mut T> {
    list.iter_mut().find(|x| get_id(x) == id).map(Arc::make_mut)
}

/// Editing referents by id, and checking held references.
///
/// Invariant (see the crate docs): writers serialize referenced content only
/// from these lists (and [`MSData::all_data_processing_ptrs`]); `Arc`s held
/// by spectra, scans and arrays are id carriers. Edits made through these
/// helpers are therefore what gets written, even though spectra may still hold
/// the pre-edit `Arc`.
impl MSData {
    /// Mutable `DataProcessing` with `id` in `data_processing_ptrs` (copy-on-write).
    pub fn data_processing_mut(&mut self, id: &str) -> Option<&mut DataProcessing> {
        find_mut(&mut self.data_processing_ptrs, id, |x| &x.id)
    }

    /// Mutable `SourceFile` with `id` in `file_description.source_file_ptrs` (copy-on-write).
    pub fn source_file_mut(&mut self, id: &str) -> Option<&mut SourceFile> {
        find_mut(&mut self.file_description.source_file_ptrs, id, |x| &x.id)
    }

    /// Mutable `Software` with `id` in `software_ptrs` (copy-on-write).
    pub fn software_mut(&mut self, id: &str) -> Option<&mut Software> {
        find_mut(&mut self.software_ptrs, id, |x| &x.id)
    }

    /// Mutable `InstrumentConfiguration` with `id` in `instrument_configuration_ptrs` (copy-on-write).
    pub fn instrument_configuration_mut(
        &mut self,
        id: &str,
    ) -> Option<&mut InstrumentConfiguration> {
        find_mut(&mut self.instrument_configuration_ptrs, id, |x| &x.id)
    }

    /// Debugging aid: lists references held by `spectrum` whose content
    /// differs from the `MSData` object with the same id (data processing,
    /// source files, instrument configurations, binary-array data processing).
    /// Content is compared by `Debug` text, so this is for tests and
    /// debug assertions, not hot paths. Empty means consistent.
    pub fn reference_inconsistencies(&self, spectrum: &Spectrum) -> Vec<String> {
        fn check<T: fmt::Debug>(
            out: &mut Vec<String>,
            what: &str,
            held: &Arc<T>,
            id: &str,
            list: &[Arc<T>],
            get_id: impl Fn(&T) -> &str,
        ) {
            if let Some(canon) = list.iter().find(|x| get_id(x) == id)
                && !Arc::ptr_eq(canon, held)
                && format!("{:?}", canon) != format!("{:?}", held)
            {
                out.push(format!(
                    "{what} \"{id}\" held by spectrum differs from MSData"
                ));
            }
        }
        let mut out = Vec::new();
        let dps = self.all_data_processing_ptrs();
        if let Some(dp) = &spectrum.data_processing_ptr {
            check(&mut out, "dataProcessing", dp, &dp.id, &dps, |x| &x.id);
        }
        for a in &spectrum.binary_data_array_ptrs {
            if let Some(dp) = &a.data_processing_ptr {
                check(&mut out, "dataProcessing", dp, &dp.id, &dps, |x| &x.id);
            }
        }
        let sfs = &self.file_description.source_file_ptrs;
        if let Some(sf) = &spectrum.source_file_ptr {
            check(&mut out, "sourceFile", sf, &sf.id, sfs, |x| &x.id);
        }
        for p in &spectrum.precursors {
            if let Some(sf) = &p.source_file_ptr {
                check(&mut out, "sourceFile", sf, &sf.id, sfs, |x| &x.id);
            }
        }
        for scan in &spectrum.scan_list.scans {
            if let Some(ic) = &scan.instrument_configuration_ptr {
                check(
                    &mut out,
                    "instrumentConfiguration",
                    ic,
                    &ic.id,
                    &self.instrument_configuration_ptrs,
                    |x| &x.id,
                );
            }
            if let Some(sf) = &scan.source_file_ptr {
                check(&mut out, "sourceFile", sf, &sf.id, sfs, |x| &x.id);
            }
        }
        out
    }

    /// `debug_assert!` that [`reference_inconsistencies`](Self::reference_inconsistencies)
    /// is empty; compiled out in release builds.
    pub fn debug_assert_references_consistent(&self, spectrum: &Spectrum) {
        if cfg!(debug_assertions) {
            let problems = self.reference_inconsistencies(spectrum);
            debug_assert!(problems.is_empty(), "inconsistent references: {problems:?}");
        }
    }
}

impl fmt::Debug for MSData {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MSData")
            .field("accession", &self.accession)
            .field("id", &self.id)
            .field("version", &self.version)
            .field("cvs", &self.cvs)
            .field("file_description", &self.file_description)
            .field("param_group_ptrs", &self.param_group_ptrs)
            .field("sample_ptrs", &self.sample_ptrs)
            .field("software_ptrs", &self.software_ptrs)
            .field("scan_settings_ptrs", &self.scan_settings_ptrs)
            .field(
                "instrument_configuration_ptrs",
                &self.instrument_configuration_ptrs,
            )
            .field("data_processing_ptrs", &self.data_processing_ptrs)
            .field("run", &self.run)
            .finish()
    }
}

/// Shared MSData. pwiz: `MSDataPtr`.
pub type MSDataPtr = Arc<MSData>;

impl_param_container!(
    FileContent,
    SourceFile,
    Contact,
    Sample,
    Component,
    Software,
    Target,
    InstrumentConfiguration,
    ProcessingMethod,
    IsolationWindow,
    SelectedIon,
    Activation,
    Precursor,
    ScanWindow,
    Scan,
    ScanList,
    BinaryDataArray,
    IntegerDataArray,
    Spectrum,
    Chromatogram,
    Run,
);
