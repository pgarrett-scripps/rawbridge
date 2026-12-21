// Ported from ProteoWizard pwiz/data/msdata/mz5/Datastructures_mz5.hpp and
// Datastructures_mz5.cpp (the *MZ5Data layouts and getType()) at ed8dc8a (Apache-2.0).
// See NOTICE.

//! mz5 HDF5 compound datatypes.
//!
//! The structs are the in-memory layouts pwiz passes to HDF5. pwiz's `unsigned long` is
//! 32 bits in the reference (Windows, LLP64) build, so the files it writes store `uint32`
//! for every id, index and accession; these structs use `u32` and so reproduce the same
//! member offsets and compound sizes (for example 128 bytes for `SpectrumMetaData`). Strings
//! are variable-length C strings (`char*`), lists are HDF5 variable-length sequences
//! (`hvl_t`), and cvParam/userParam text is fixed-length (128/256/128/64 bytes). Reading
//! converts by member name, so files with 64-bit members (pwiz on Linux) read too.

// The writer (feature `hdf5-c-write`) uses the rest.
#![cfg_attr(not(feature = "hdf5-c-write"), allow(dead_code))]

#[cfg(feature = "hdf5-c-write")]
use crate::hdf5fmt::h5::{self, Compound, Hid};
#[cfg(feature = "hdf5-c-write")]
use rawbridge_msdata::io::Result;
#[cfg(feature = "hdf5-c-write")]
use std::ffi::{c_char, c_void};
#[cfg(feature = "hdf5-c-write")]
use std::mem::{offset_of, size_of};

/// pwiz `ULONG_MAX` in the reference build: "no reference".
pub const NO_REF: u32 = u32::MAX;
/// pwiz `CVL`: cvParam value length.
pub const CVL: usize = 128;
/// pwiz `USRVL`: userParam value length.
pub const USRVL: usize = 128;
/// pwiz `USRNL`: userParam name length.
pub const USRNL: usize = 256;
/// pwiz `USRTL`: userParam type length.
pub const USRTL: usize = 64;

#[cfg(feature = "hdf5-c-write")]
/// HDF5 `hvl_t`.
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Hvl {
    pub len: usize,
    pub p: *mut c_void,
}

#[cfg(feature = "hdf5-c-write")]
impl Default for Hvl {
    fn default() -> Self {
        Hvl {
            len: 0,
            p: std::ptr::null_mut(),
        }
    }
}

#[cfg(feature = "hdf5-c-write")]
/// A C string pointer (`char*`, HDF5 variable-length string).
pub type CStr = *mut c_char;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct FileInformationMZ5 {
    pub major_version: u16,
    pub minor_version: u16,
    pub did_filtering: u16,
    pub delta_mz: u16,
    pub translate_inten: u16,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ContVocabMZ5 {
    pub uri: CStr,
    pub fullname: CStr,
    pub id: CStr,
    pub version: CStr,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CVRefMZ5 {
    pub name: CStr,
    pub prefix: CStr,
    pub accession: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct UserParamMZ5 {
    pub name: [u8; USRNL],
    pub value: [u8; USRVL],
    pub type_: [u8; USRTL],
    pub unit_cv_ref_id: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CVParamMZ5 {
    pub value: [u8; CVL],
    pub type_cv_ref_id: u32,
    pub unit_cv_ref_id: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RefMZ5 {
    pub ref_id: u32,
}

impl Default for RefMZ5 {
    fn default() -> Self {
        RefMZ5 { ref_id: NO_REF }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ParamListMZ5 {
    pub cv_start: u32,
    pub cv_end: u32,
    pub usr_start: u32,
    pub usr_end: u32,
    pub ref_start: u32,
    pub ref_end: u32,
}

impl ParamListMZ5 {
    /// pwiz `ParamListMZ5::empty()`.
    pub fn empty(&self) -> bool {
        self.cv_end == 0 && self.usr_end == 0 && self.ref_end == 0
    }
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ParamGroupMZ5 {
    pub id: CStr,
    pub params: ParamListMZ5,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SourceFileMZ5 {
    pub id: CStr,
    pub location: CStr,
    pub name: CStr,
    pub params: ParamListMZ5,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SampleMZ5 {
    pub id: CStr,
    pub name: CStr,
    pub params: ParamListMZ5,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SoftwareMZ5 {
    pub id: CStr,
    pub version: CStr,
    pub params: ParamListMZ5,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ScanSettingMZ5 {
    pub id: CStr,
    pub params: ParamListMZ5,
    /// `RefMZ5`s.
    pub source_file_ids: Hvl,
    /// `ParamListMZ5`s.
    pub targets: Hvl,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ComponentMZ5 {
    pub params: ParamListMZ5,
    pub order: u32,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ComponentsMZ5 {
    pub sources: Hvl,
    pub analyzers: Hvl,
    pub detectors: Hvl,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct InstrumentConfigurationMZ5 {
    pub id: CStr,
    pub params: ParamListMZ5,
    pub components: ComponentsMZ5,
    pub scan_setting_ref_id: RefMZ5,
    pub software_ref_id: RefMZ5,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ProcessingMethodMZ5 {
    pub params: ParamListMZ5,
    pub software_ref_id: RefMZ5,
    pub order: u32,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DataProcessingMZ5 {
    pub id: CStr,
    /// `ProcessingMethodMZ5`s.
    pub methods: Hvl,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PrecursorMZ5 {
    pub external_spectrum_id: CStr,
    pub params: ParamListMZ5,
    pub activation: ParamListMZ5,
    pub isolation_window: ParamListMZ5,
    /// `ParamListMZ5`s.
    pub selected_ions: Hvl,
    pub spectrum_ref_id: RefMZ5,
    pub source_file_ref_id: RefMZ5,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ChromatogramMZ5 {
    pub id: CStr,
    pub params: ParamListMZ5,
    pub precursor: PrecursorMZ5,
    pub product_isolation_window: ParamListMZ5,
    pub data_processing_ref_id: RefMZ5,
    pub index: u32,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct ScanMZ5 {
    pub external_spectrum_id: CStr,
    pub params: ParamListMZ5,
    /// `ParamListMZ5`s.
    pub scan_windows: Hvl,
    pub instrument_configuration_ref_id: RefMZ5,
    pub source_file_ref_id: RefMZ5,
    pub spectrum_ref_id: RefMZ5,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct ScansMZ5 {
    pub params: ParamListMZ5,
    /// `ScanMZ5`s.
    pub scans: Hvl,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct SpectrumMZ5 {
    pub id: CStr,
    pub spot_id: CStr,
    pub params: ParamListMZ5,
    pub scan_list: ScansMZ5,
    /// `PrecursorMZ5`s.
    pub precursors: Hvl,
    /// `ParamListMZ5`s (product isolation windows).
    pub products: Hvl,
    pub data_processing_ref_id: RefMZ5,
    pub source_file_ref_id: RefMZ5,
    pub index: u32,
}

#[cfg(feature = "hdf5-c-write")]
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct RunMZ5 {
    pub id: CStr,
    pub start_time_stamp: CStr,
    pub fid: CStr,
    pub facc: CStr,
    pub params: ParamListMZ5,
    pub default_spectrum_dp: RefMZ5,
    pub default_chromatogram_dp: RefMZ5,
    pub default_instrument: RefMZ5,
    pub source_file: RefMZ5,
    pub sample: RefMZ5,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct BinaryDataMZ5 {
    pub x_params: ParamListMZ5,
    pub y_params: ParamListMZ5,
    pub x_dp: RefMZ5,
    pub y_dp: RefMZ5,
}

impl BinaryDataMZ5 {
    /// pwiz `BinaryDataMZ5::empty()`.
    pub fn empty(&self) -> bool {
        self.x_params.empty()
            && self.y_params.empty()
            && self.x_dp.ref_id == NO_REF
            && self.y_dp.ref_id == NO_REF
    }
}

#[cfg(feature = "hdf5-c-write")]
/// The HDF5 types of every mz5 struct, built once per file (pwiz `*::getType()`).
pub struct Types {
    pub file_information: Hid,
    pub cont_vocab: Hid,
    pub cv_ref: Hid,
    pub user_param: Hid,
    pub cv_param: Hid,
    pub ref_: Hid,
    pub param_list: Hid,
    pub param_group: Hid,
    pub source_file: Hid,
    pub sample: Hid,
    pub software: Hid,
    pub scan_setting: Hid,
    pub instrument_configuration: Hid,
    pub data_processing: Hid,
    pub run: Hid,
    pub spectrum: Hid,
    pub chromatogram: Hid,
    pub binary_data: Hid,
}

#[cfg(feature = "hdf5-c-write")]
impl Types {
    pub fn new() -> Result<Types> {
        let ulong = h5::t_ulong();
        let ushort = h5::t_ushort();
        let vs = h5::vstring_type()?;
        let s = vs.id();

        let file_information = Compound::new(size_of::<FileInformationMZ5>())?
            .member(
                "majorVersion",
                offset_of!(FileInformationMZ5, major_version),
                ushort,
            )?
            .member(
                "minorVersion",
                offset_of!(FileInformationMZ5, minor_version),
                ushort,
            )?
            .member(
                "didFiltering",
                offset_of!(FileInformationMZ5, did_filtering),
                ushort,
            )?
            .member("deltaMZ", offset_of!(FileInformationMZ5, delta_mz), ushort)?
            .member(
                "translateInten",
                offset_of!(FileInformationMZ5, translate_inten),
                ushort,
            )?
            .build();
        let cont_vocab = Compound::new(size_of::<ContVocabMZ5>())?
            .member("uri", offset_of!(ContVocabMZ5, uri), s)?
            .member("fullname", offset_of!(ContVocabMZ5, fullname), s)?
            .member("id", offset_of!(ContVocabMZ5, id), s)?
            .member("version", offset_of!(ContVocabMZ5, version), s)?
            .build();
        let cv_ref = Compound::new(size_of::<CVRefMZ5>())?
            .member("name", offset_of!(CVRefMZ5, name), s)?
            .member("prefix", offset_of!(CVRefMZ5, prefix), s)?
            .member("accession", offset_of!(CVRefMZ5, accession), ulong)?
            .build();
        let (n, v, t) = (
            h5::fstring_type(USRNL)?,
            h5::fstring_type(USRVL)?,
            h5::fstring_type(USRTL)?,
        );
        let user_param = Compound::new(size_of::<UserParamMZ5>())?
            .member("name", offset_of!(UserParamMZ5, name), n.id())?
            .member("value", offset_of!(UserParamMZ5, value), v.id())?
            .member("type", offset_of!(UserParamMZ5, type_), t.id())?
            .member("uRefID", offset_of!(UserParamMZ5, unit_cv_ref_id), ulong)?
            .build();
        let cvl = h5::fstring_type(CVL)?;
        let cv_param = Compound::new(size_of::<CVParamMZ5>())?
            .member("value", offset_of!(CVParamMZ5, value), cvl.id())?
            .member("cvRefID", offset_of!(CVParamMZ5, type_cv_ref_id), ulong)?
            .member("uRefID", offset_of!(CVParamMZ5, unit_cv_ref_id), ulong)?
            .build();
        let ref_ = Compound::new(size_of::<RefMZ5>())?
            .member("refID", offset_of!(RefMZ5, ref_id), ulong)?
            .build();
        let param_list = Compound::new(size_of::<ParamListMZ5>())?
            .member("cvstart", offset_of!(ParamListMZ5, cv_start), ulong)?
            .member("cvend", offset_of!(ParamListMZ5, cv_end), ulong)?
            .member("usrstart", offset_of!(ParamListMZ5, usr_start), ulong)?
            .member("usrend", offset_of!(ParamListMZ5, usr_end), ulong)?
            .member("refstart", offset_of!(ParamListMZ5, ref_start), ulong)?
            .member("refend", offset_of!(ParamListMZ5, ref_end), ulong)?
            .build();
        let pl = param_list.id();
        let r = ref_.id();
        let ref_list = h5::vlen_type(r)?;
        let param_lists = h5::vlen_type(pl)?;

        let param_group = Compound::new(size_of::<ParamGroupMZ5>())?
            .member("id", offset_of!(ParamGroupMZ5, id), s)?
            .member("params", offset_of!(ParamGroupMZ5, params), pl)?
            .build();
        let source_file = Compound::new(size_of::<SourceFileMZ5>())?
            .member("id", offset_of!(SourceFileMZ5, id), s)?
            .member("location", offset_of!(SourceFileMZ5, location), s)?
            .member("name", offset_of!(SourceFileMZ5, name), s)?
            .member("params", offset_of!(SourceFileMZ5, params), pl)?
            .build();
        let sample = Compound::new(size_of::<SampleMZ5>())?
            .member("id", offset_of!(SampleMZ5, id), s)?
            .member("name", offset_of!(SampleMZ5, name), s)?
            .member("params", offset_of!(SampleMZ5, params), pl)?
            .build();
        let software = Compound::new(size_of::<SoftwareMZ5>())?
            .member("id", offset_of!(SoftwareMZ5, id), s)?
            .member("version", offset_of!(SoftwareMZ5, version), s)?
            .member("params", offset_of!(SoftwareMZ5, params), pl)?
            .build();
        let scan_setting = Compound::new(size_of::<ScanSettingMZ5>())?
            .member("id", offset_of!(ScanSettingMZ5, id), s)?
            .member("params", offset_of!(ScanSettingMZ5, params), pl)?
            .member(
                "refSourceFiles",
                offset_of!(ScanSettingMZ5, source_file_ids),
                ref_list.id(),
            )?
            .member(
                "targets",
                offset_of!(ScanSettingMZ5, targets),
                param_lists.id(),
            )?
            .build();
        let component = Compound::new(size_of::<ComponentMZ5>())?
            .member("paramList", offset_of!(ComponentMZ5, params), pl)?
            .member("order", offset_of!(ComponentMZ5, order), ulong)?
            .build();
        let component_list = h5::vlen_type(component.id())?;
        let cl = component_list.id();
        let components = Compound::new(size_of::<ComponentsMZ5>())?
            .member("sources", offset_of!(ComponentsMZ5, sources), cl)?
            .member("analyzers", offset_of!(ComponentsMZ5, analyzers), cl)?
            .member("detectors", offset_of!(ComponentsMZ5, detectors), cl)?
            .build();
        let instrument_configuration = Compound::new(size_of::<InstrumentConfigurationMZ5>())?
            .member("id", offset_of!(InstrumentConfigurationMZ5, id), s)?
            .member("params", offset_of!(InstrumentConfigurationMZ5, params), pl)?
            .member(
                "components",
                offset_of!(InstrumentConfigurationMZ5, components),
                components.id(),
            )?
            .member(
                "refScanSetting",
                offset_of!(InstrumentConfigurationMZ5, scan_setting_ref_id),
                r,
            )?
            .member(
                "refSoftware",
                offset_of!(InstrumentConfigurationMZ5, software_ref_id),
                r,
            )?
            .build();
        let processing_method = Compound::new(size_of::<ProcessingMethodMZ5>())?
            .member("params", offset_of!(ProcessingMethodMZ5, params), pl)?
            .member(
                "refSoftware",
                offset_of!(ProcessingMethodMZ5, software_ref_id),
                r,
            )?
            .member("order", offset_of!(ProcessingMethodMZ5, order), ulong)?
            .build();
        let pm_list = h5::vlen_type(processing_method.id())?;
        let data_processing = Compound::new(size_of::<DataProcessingMZ5>())?
            .member("id", offset_of!(DataProcessingMZ5, id), s)?
            .member(
                "method",
                offset_of!(DataProcessingMZ5, methods),
                pm_list.id(),
            )?
            .build();
        let precursor = Compound::new(size_of::<PrecursorMZ5>())?
            .member(
                "externalSpectrumId",
                offset_of!(PrecursorMZ5, external_spectrum_id),
                s,
            )?
            .member("params", offset_of!(PrecursorMZ5, params), pl)?
            .member("activation", offset_of!(PrecursorMZ5, activation), pl)?
            .member(
                "isolationWindow",
                offset_of!(PrecursorMZ5, isolation_window),
                pl,
            )?
            .member(
                "selectedIonList",
                offset_of!(PrecursorMZ5, selected_ions),
                param_lists.id(),
            )?
            .member("refSpectrum", offset_of!(PrecursorMZ5, spectrum_ref_id), r)?
            .member(
                "refSourceFile",
                offset_of!(PrecursorMZ5, source_file_ref_id),
                r,
            )?
            .build();
        let precursor_list = h5::vlen_type(precursor.id())?;
        let chromatogram = Compound::new(size_of::<ChromatogramMZ5>())?
            .member("id", offset_of!(ChromatogramMZ5, id), s)?
            .member("params", offset_of!(ChromatogramMZ5, params), pl)?
            .member(
                "precursor",
                offset_of!(ChromatogramMZ5, precursor),
                precursor.id(),
            )?
            .member(
                "productIsolationWindow",
                offset_of!(ChromatogramMZ5, product_isolation_window),
                pl,
            )?
            .member(
                "refDataProcessing",
                offset_of!(ChromatogramMZ5, data_processing_ref_id),
                r,
            )?
            .member("index", offset_of!(ChromatogramMZ5, index), ulong)?
            .build();
        let scan = Compound::new(size_of::<ScanMZ5>())?
            .member(
                "externalSpectrumID",
                offset_of!(ScanMZ5, external_spectrum_id),
                s,
            )?
            .member("params", offset_of!(ScanMZ5, params), pl)?
            .member(
                "scanWindowList",
                offset_of!(ScanMZ5, scan_windows),
                param_lists.id(),
            )?
            .member(
                "refInstrumentConfiguration",
                offset_of!(ScanMZ5, instrument_configuration_ref_id),
                r,
            )?
            .member("refSourceFile", offset_of!(ScanMZ5, source_file_ref_id), r)?
            .member("refSpectrum", offset_of!(ScanMZ5, spectrum_ref_id), r)?
            .build();
        let scan_list = h5::vlen_type(scan.id())?;
        let scans = Compound::new(size_of::<ScansMZ5>())?
            .member("params", offset_of!(ScansMZ5, params), pl)?
            .member("scanList", offset_of!(ScansMZ5, scans), scan_list.id())?
            .build();
        let spectrum = Compound::new(size_of::<SpectrumMZ5>())?
            .member("id", offset_of!(SpectrumMZ5, id), s)?
            .member("spotID", offset_of!(SpectrumMZ5, spot_id), s)?
            .member("params", offset_of!(SpectrumMZ5, params), pl)?
            .member("scanList", offset_of!(SpectrumMZ5, scan_list), scans.id())?
            .member(
                "precursors",
                offset_of!(SpectrumMZ5, precursors),
                precursor_list.id(),
            )?
            .member(
                "products",
                offset_of!(SpectrumMZ5, products),
                param_lists.id(),
            )?
            .member(
                "refDataProcessing",
                offset_of!(SpectrumMZ5, data_processing_ref_id),
                r,
            )?
            .member(
                "refSourceFile",
                offset_of!(SpectrumMZ5, source_file_ref_id),
                r,
            )?
            .member("index", offset_of!(SpectrumMZ5, index), ulong)?
            .build();
        let run = Compound::new(size_of::<RunMZ5>())?
            .member("id", offset_of!(RunMZ5, id), s)?
            .member("startTimeStamp", offset_of!(RunMZ5, start_time_stamp), s)?
            .member("fid", offset_of!(RunMZ5, fid), s)?
            .member("facc", offset_of!(RunMZ5, facc), s)?
            .member("params", offset_of!(RunMZ5, params), pl)?
            .member("refSpectrumDP", offset_of!(RunMZ5, default_spectrum_dp), r)?
            .member(
                "refChromatogramDP",
                offset_of!(RunMZ5, default_chromatogram_dp),
                r,
            )?
            .member(
                "refDefaultInstrument",
                offset_of!(RunMZ5, default_instrument),
                r,
            )?
            .member("refSourceFile", offset_of!(RunMZ5, source_file), r)?
            .member("refSample", offset_of!(RunMZ5, sample), r)?
            .build();
        let binary_data = Compound::new(size_of::<BinaryDataMZ5>())?
            .member("xParams", offset_of!(BinaryDataMZ5, x_params), pl)?
            .member("yParams", offset_of!(BinaryDataMZ5, y_params), pl)?
            .member("xrefDataProcessing", offset_of!(BinaryDataMZ5, x_dp), r)?
            .member("yrefDataProcessing", offset_of!(BinaryDataMZ5, y_dp), r)?
            .build();
        Ok(Types {
            file_information,
            cont_vocab,
            cv_ref,
            user_param,
            cv_param,
            ref_,
            param_list,
            param_group,
            source_file,
            sample,
            software,
            scan_setting,
            instrument_configuration,
            data_processing,
            run,
            spectrum,
            chromatogram,
            binary_data,
        })
    }
}

#[cfg(feature = "hdf5-c-write")]
/// Copies `s` into a fixed-length field as pwiz's `strncpy(dst, src, N); dst[N-1] = 0`.
pub fn fixed<const N: usize>(s: &str) -> [u8; N] {
    let mut out = [0u8; N];
    let b = s.as_bytes();
    let b = &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())];
    let n = b.len().min(N);
    out[..n].copy_from_slice(&b[..n]);
    out[N - 1] = 0;
    out
}

#[cfg(all(test, feature = "hdf5-c-write"))]
mod tests {
    use super::*;

    /// The compound sizes and offsets of the reference (Windows) build, as seen in the
    /// oracle's files (h5py: `SpectrumMetaData` itemsize 128, offsets 0, 8, 16, 40, 80, 96,
    /// 112, 116, 120).
    #[test]
    fn layouts_match_reference_build() {
        assert_eq!(size_of::<SpectrumMZ5>(), 128);
        assert_eq!(offset_of!(SpectrumMZ5, scan_list), 40);
        assert_eq!(offset_of!(SpectrumMZ5, precursors), 80);
        assert_eq!(offset_of!(SpectrumMZ5, products), 96);
        assert_eq!(offset_of!(SpectrumMZ5, data_processing_ref_id), 112);
        assert_eq!(offset_of!(SpectrumMZ5, index), 120);
        assert_eq!(size_of::<ScansMZ5>(), 40);
        assert_eq!(size_of::<CVParamMZ5>(), 136);
        assert_eq!(size_of::<UserParamMZ5>(), 452);
        assert_eq!(size_of::<PrecursorMZ5>(), 104);
        assert_eq!(size_of::<ChromatogramMZ5>(), 168);
        assert_eq!(size_of::<InstrumentConfigurationMZ5>(), 88);
        assert_eq!(size_of::<RunMZ5>(), 80);
        assert_eq!(size_of::<BinaryDataMZ5>(), 56);
        Types::new().unwrap();
    }

    #[test]
    fn fixed_strings_truncate_like_strncpy() {
        let f: [u8; 4] = fixed("abcdef");
        assert_eq!(&f, b"abc\0");
        let f: [u8; 4] = fixed("a");
        assert_eq!(&f, b"a\0\0\0");
    }
}
