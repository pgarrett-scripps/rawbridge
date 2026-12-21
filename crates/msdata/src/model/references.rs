// Ported from ProteoWizard pwiz/data/msdata/References.hpp and References.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! Replaces placeholder references (objects holding only an `id`) with the
//! real objects from an [`MSData`].
//!
//! pwiz counterpart: `pwiz::msdata::References::resolve`. A parser creates
//! `Arc::new(Software::new("id"))` for a `softwareRef="id"` and calls
//! [`resolve_msdata`] (or [`Resolve::resolve`] on a lazily parsed spectrum)
//! afterwards, exactly like pwiz. Objects held in `Arc`s are updated with
//! `Arc::make_mut` (copy-on-write), so a shared object is copied rather than
//! changed under other holders.

use crate::model::error::{Error, Result};
use crate::model::lists::{ChromatogramListSimple, SpectrumListSimple};
use crate::model::msdata::*;
use crate::model::params::{ParamContainer, ParamGroup, ParamGroupPtr};
use std::sync::Arc;

/// Snapshot of everything a reference can point at: the `MSData` lists plus
/// the run's default instrument configuration and source file.
///
/// Lazy spectrum lists (mzML, mz5 readers) hold this, built with
/// [`MSData::referents`], instead of pwiz's `const MSData&`; it is cheap
/// (vectors of `Arc`s) and does not borrow the `MSData`.
#[derive(Clone, Debug, Default)]
pub struct Referents {
    /// `MSData::param_group_ptrs`.
    pub param_group_ptrs: Vec<ParamGroupPtr>,
    /// `MSData::file_description.source_file_ptrs`.
    pub source_file_ptrs: Vec<SourceFilePtr>,
    /// `MSData::sample_ptrs`.
    pub sample_ptrs: Vec<SamplePtr>,
    /// `MSData::software_ptrs`.
    pub software_ptrs: Vec<SoftwarePtr>,
    /// `MSData::instrument_configuration_ptrs`.
    pub instrument_configuration_ptrs: Vec<InstrumentConfigurationPtr>,
    /// `MSData::data_processing_ptrs`.
    pub data_processing_ptrs: Vec<DataProcessingPtr>,
    /// `MSData::run.default_instrument_configuration_ptr` (default for scans without one).
    pub default_instrument_configuration_ptr: Option<InstrumentConfigurationPtr>,
    /// `MSData::run.default_source_file_ptr`.
    pub default_source_file_ptr: Option<SourceFilePtr>,
}

impl MSData {
    /// Snapshot of the referent lists for [`Resolve`]. Take it after the
    /// `MSData` header is complete (and resolved).
    pub fn referents(&self) -> Referents {
        Referents {
            param_group_ptrs: self.param_group_ptrs.clone(),
            source_file_ptrs: self.file_description.source_file_ptrs.clone(),
            sample_ptrs: self.sample_ptrs.clone(),
            software_ptrs: self.software_ptrs.clone(),
            instrument_configuration_ptrs: self.instrument_configuration_ptrs.clone(),
            data_processing_ptrs: self.data_processing_ptrs.clone(),
            default_instrument_configuration_ptr: self
                .run
                .default_instrument_configuration_ptr
                .clone(),
            default_source_file_ptr: self.run.default_source_file_ptr.clone(),
        }
    }
}

/// Objects that can be referenced by id.
pub trait HasId {
    /// The object's id.
    fn id(&self) -> &str;
    /// Type name in pwiz exception text (MSVC `typeid().name()` style).
    const TYPE_NAME: &'static str;
}

macro_rules! has_id {
    ($t:ty, $name:literal) => {
        impl HasId for $t {
            fn id(&self) -> &str {
                &self.id
            }
            const TYPE_NAME: &'static str = $name;
        }
    };
}

has_id!(ParamGroup, "struct pwiz::data::ParamGroup");
has_id!(SourceFile, "struct pwiz::msdata::SourceFile");
has_id!(Sample, "struct pwiz::msdata::Sample");
has_id!(Software, "struct pwiz::msdata::Software");
has_id!(ScanSettings, "struct pwiz::msdata::ScanSettings");
has_id!(
    InstrumentConfiguration,
    "struct pwiz::msdata::InstrumentConfiguration"
);
has_id!(DataProcessing, "struct pwiz::msdata::DataProcessing");

/// Resolves one reference against a referent list (no-op for `None` or an empty id).
/// pwiz: `resolve(shared_ptr<T>&, const vector<shared_ptr<T>>&)`.
pub fn resolve_ref<T: HasId>(
    reference: &mut Option<Arc<T>>,
    referent_list: &[Arc<T>],
) -> Result<()> {
    if let Some(r) = reference {
        resolve_ptr(r, referent_list)?;
    }
    Ok(())
}

fn resolve_ptr<T: HasId>(reference: &mut Arc<T>, referent_list: &[Arc<T>]) -> Result<()> {
    if reference.id().is_empty() {
        return Ok(());
    }
    match referent_list.iter().find(|r| r.id() == reference.id()) {
        Some(found) => {
            *reference = found.clone();
            Ok(())
        }
        None => {
            let mut msg = format!(
                "[References::resolve()] Failed to resolve reference.\n  object type: {}\n  reference id: {}\n  referent list: {}\n",
                T::TYPE_NAME,
                reference.id(),
                referent_list.len()
            );
            for r in referent_list {
                msg.push_str(&format!("    {}\n", r.id()));
            }
            Err(Error::Runtime(msg))
        }
    }
}

/// Resolves each reference in a vector. pwiz: `resolve(vector<shared_ptr<T>>&, const vector<shared_ptr<T>>&)`.
pub fn resolve_refs<T: HasId>(references: &mut [Arc<T>], referent_list: &[Arc<T>]) -> Result<()> {
    for r in references {
        resolve_ptr(r, referent_list)?;
    }
    Ok(())
}

/// Resolves the references inside an object. pwiz: the `References::resolve` overloads.
pub trait Resolve {
    /// pwiz `References::resolve(object, msd)`, against a [`Referents`] snapshot.
    fn resolve(&mut self, r: &Referents) -> Result<()>;

    /// Convenience: resolve against `msd.referents()` (pwiz's `const MSData&` form).
    fn resolve_with_msdata(&mut self, msd: &MSData) -> Result<()> {
        self.resolve(&msd.referents())
    }
}

impl Resolve for ParamContainer {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        resolve_refs(&mut self.param_group_ptrs, &r.param_group_ptrs)
    }
}

impl<T: Resolve> Resolve for Vec<T> {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        for o in self {
            o.resolve(r)?;
        }
        Ok(())
    }
}

impl<T: Resolve + Clone> Resolve for Arc<T> {
    /// pwiz `resolve(vector<shared_ptr<T>>&, msd)` resolves each pointee in place.
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        Arc::make_mut(self).resolve(r)
    }
}

macro_rules! resolve_params_only {
    ($($t:ty),*) => {$(
        impl Resolve for $t {
            fn resolve(&mut self, r: &Referents) -> Result<()> {
                self.params.resolve(r)
            }
        }
    )*};
}

resolve_params_only!(
    ParamGroup,
    FileContent,
    SourceFile,
    Contact,
    Sample,
    Component,
    Target,
    IsolationWindow,
    SelectedIon,
    Activation,
    ScanWindow
);

impl Resolve for FileDescription {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        self.file_content.resolve(r)?;
        self.source_file_ptrs.resolve(r)?;
        self.contacts.resolve(r)
    }
}

impl Resolve for ComponentList {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        self.0.resolve(r)
    }
}

impl Resolve for InstrumentConfiguration {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        self.params.resolve(r)?;
        self.component_list.resolve(r)?;
        resolve_ref(&mut self.software_ptr, &r.software_ptrs)
    }
}

impl Resolve for ProcessingMethod {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        self.params.resolve(r)?;
        resolve_ref(&mut self.software_ptr, &r.software_ptrs)
    }
}

impl Resolve for DataProcessing {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        self.processing_methods.resolve(r)
    }
}

impl Resolve for ScanSettings {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        resolve_refs(&mut self.source_file_ptrs, &r.source_file_ptrs)?;
        self.targets.resolve(r)
    }
}

impl Resolve for Precursor {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        self.params.resolve(r)?;
        resolve_ref(&mut self.source_file_ptr, &r.source_file_ptrs)?;
        self.isolation_window.resolve(r)?;
        self.selected_ions.resolve(r)?;
        self.activation.resolve(r)
    }
}

impl Resolve for Product {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        self.isolation_window.resolve(r)
    }
}

impl Resolve for Scan {
    /// Also defaults a missing instrument configuration to the run's default.
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        self.params.resolve(r)?;
        if self.instrument_configuration_ptr.is_none() {
            self.instrument_configuration_ptr = r.default_instrument_configuration_ptr.clone();
        }
        resolve_ref(
            &mut self.instrument_configuration_ptr,
            &r.instrument_configuration_ptrs,
        )?;
        self.scan_windows.resolve(r)
    }
}

impl Resolve for ScanList {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        self.params.resolve(r)?;
        self.scans.resolve(r)
    }
}

impl Resolve for BinaryDataArray {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        self.params.resolve(r)?;
        resolve_ref(&mut self.data_processing_ptr, &r.data_processing_ptrs)
    }
}

impl Resolve for Spectrum {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        self.params.resolve(r)?;
        resolve_ref(&mut self.data_processing_ptr, &r.data_processing_ptrs)?;
        resolve_ref(&mut self.source_file_ptr, &r.source_file_ptrs)?;
        self.scan_list.resolve(r)?;
        self.precursors.resolve(r)?;
        self.products.resolve(r)?;
        self.binary_data_array_ptrs.resolve(r)
    }
}

impl Resolve for Chromatogram {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        self.params.resolve(r)?;
        resolve_ref(&mut self.data_processing_ptr, &r.data_processing_ptrs)?;
        self.binary_data_array_ptrs.resolve(r)
    }
}

impl Resolve for Run {
    fn resolve(&mut self, r: &Referents) -> Result<()> {
        self.params.resolve(r)?;
        resolve_ref(
            &mut self.default_instrument_configuration_ptr,
            &r.instrument_configuration_ptrs,
        )?;
        resolve_ref(&mut self.sample_ptr, &r.sample_ptrs)?;
        resolve_ref(&mut self.default_source_file_ptr, &r.source_file_ptrs)
    }
}

/// Resolves all references in `msd`, in pwiz's order: param groups, samples,
/// instrument configurations, data processing, scan settings, run, then the
/// spectra/chromatograms of `SpectrumListSimple`/`ChromatogramListSimple`.
/// Each step resolves against a fresh [`Referents`] snapshot taken after the
/// previous steps, so later steps see already-resolved objects (as pwiz does
/// through its shared pointers).
///
/// pwiz: `References::resolve(MSData&)` (which, like here, does not touch
/// `fileDescription` or `softwarePtrs`).
///
/// Limit: param groups are resolved in list order, each against the list as
/// it stands; a group referencing a group *later* in the list gets that
/// group's unresolved copy (pwiz would see the resolved object). mzML does not
/// allow nested `referenceableParamGroup` references, so this only affects
/// hand-built documents.
pub fn resolve_msdata(msd: &mut MSData) -> Result<()> {
    for i in 0..msd.param_group_ptrs.len() {
        let snapshot = msd.param_group_ptrs.clone();
        let pg = Arc::make_mut(&mut msd.param_group_ptrs[i]);
        resolve_refs(&mut pg.params.param_group_ptrs, &snapshot)?;
    }
    let r = msd.referents();
    msd.sample_ptrs.resolve(&r)?;
    let r = msd.referents();
    msd.instrument_configuration_ptrs.resolve(&r)?;
    let r = msd.referents();
    msd.data_processing_ptrs.resolve(&r)?;
    let r = msd.referents();
    msd.scan_settings_ptrs.resolve(&r)?;
    let r = msd.referents();
    msd.run.resolve(&r)?;
    let r = msd.referents();
    if let Some(sl) = msd.run.spectrum_list_ptr.as_mut() {
        resolve_simple_spectra(sl, &r)?;
    }
    if let Some(cl) = msd.run.chromatogram_list_ptr.as_mut() {
        resolve_simple_chromatograms(cl, &r)?;
    }
    Ok(())
}

fn resolve_simple_spectra(
    sl: &mut crate::model::lists::SpectrumListPtr,
    r: &Referents,
) -> Result<()> {
    if let Some(list) = Arc::get_mut(sl) {
        if let Some(simple) = list.as_any_mut().downcast_mut::<SpectrumListSimple>() {
            return simple.spectra.resolve(r);
        }
        return Ok(());
    }
    // shared: resolve a copy and replace this MSData's pointer
    if let Some(simple) = sl.downcast_ref::<SpectrumListSimple>() {
        let mut copy = simple.clone();
        copy.spectra.resolve(r)?;
        *sl = Arc::new(copy);
    }
    Ok(())
}

fn resolve_simple_chromatograms(
    cl: &mut crate::model::lists::ChromatogramListPtr,
    r: &Referents,
) -> Result<()> {
    if let Some(list) = Arc::get_mut(cl) {
        if let Some(simple) = list.as_any_mut().downcast_mut::<ChromatogramListSimple>() {
            return simple.chromatograms.resolve(r);
        }
        return Ok(());
    }
    if let Some(simple) = cl.downcast_ref::<ChromatogramListSimple>() {
        let mut copy = simple.clone();
        copy.chromatograms.resolve(r)?;
        *cl = Arc::new(copy);
    }
    Ok(())
}
