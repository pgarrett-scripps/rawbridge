// Ported from ProteoWizard pwiz/data/msdata/mz5/Configuration_mz5.cpp, Connection_mz5.cpp and
// Translator_mz5.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! `Configuration_mz5`, `Connection_mz5` and `Translator_mz5`.
//!
//! Reading ([`ConnectionRead`]) goes through `hdf5-pure`; writing ([`Connection`], feature
//! `hdf5-c-write`) through the HDF5 C library, because `hdf5-pure` cannot write compound types
//! with variable-length members.

// The writer (feature `hdf5-c-write`) uses the rest.
#![cfg_attr(not(feature = "hdf5-c-write"), allow(dead_code))]

use super::types::FileInformationMZ5;
#[cfg(feature = "hdf5-c-write")]
use super::types::Types;
#[cfg(feature = "hdf5-c-write")]
use crate::hdf5fmt::h5::{self, Dataset, DatasetCreate, File};
use crate::hdf5fmt::pure::{H5Dataset, H5File, Value};
use rawbridge_msdata::io::{Error, Result, WriteConfig};
use rawbridge_msdata::numcodec::{Compression, Precision};
use std::collections::BTreeMap;
#[cfg(feature = "hdf5-c-write")]
use std::ffi::c_void;

/// pwiz `MZ5_FILE_MAJOR_VERSION`.
pub const MZ5_FILE_MAJOR_VERSION: u16 = 0;
/// pwiz `MZ5_FILE_MINOR_VERSION`.
pub const MZ5_FILE_MINOR_VERSION: u16 = 10;

/// pwiz `Configuration_mz5::MZ5DataSets`, with the dataset names.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[allow(missing_docs)]
pub enum DataSet {
    ControlledVocabulary,
    CVReference,
    CVParam,
    UserParam,
    RefParam,
    FileContent,
    Contact,
    ParamGroups,
    SourceFiles,
    Samples,
    Software,
    ScanSetting,
    InstrumentConfiguration,
    DataProcessing,
    Run,
    SpectrumMetaData,
    SpectrumBinaryMetaData,
    ChromatogramMetaData,
    ChromatogramBinaryMetaData,
    ChromatogramIndex,
    SpectrumIndex,
    SpectrumMZ,
    SpectrumIntensity,
    ChomatogramTime,
    ChromatogramIntensity,
    FileInformation,
}

impl DataSet {
    /// All datasets.
    pub const ALL: [DataSet; 26] = [
        DataSet::ControlledVocabulary,
        DataSet::CVReference,
        DataSet::CVParam,
        DataSet::UserParam,
        DataSet::RefParam,
        DataSet::FileContent,
        DataSet::Contact,
        DataSet::ParamGroups,
        DataSet::SourceFiles,
        DataSet::Samples,
        DataSet::Software,
        DataSet::ScanSetting,
        DataSet::InstrumentConfiguration,
        DataSet::DataProcessing,
        DataSet::Run,
        DataSet::SpectrumMetaData,
        DataSet::SpectrumBinaryMetaData,
        DataSet::ChromatogramMetaData,
        DataSet::ChromatogramBinaryMetaData,
        DataSet::ChromatogramIndex,
        DataSet::SpectrumIndex,
        DataSet::SpectrumMZ,
        DataSet::SpectrumIntensity,
        DataSet::ChomatogramTime,
        DataSet::ChromatogramIntensity,
        DataSet::FileInformation,
    ];

    /// pwiz `getNameFor` (including the misspelt `ChomatogramTime`).
    pub fn name(self) -> &'static str {
        match self {
            DataSet::ControlledVocabulary => "ControlledVocabulary",
            DataSet::CVReference => "CVReference",
            DataSet::CVParam => "CVParam",
            DataSet::UserParam => "UserParam",
            DataSet::RefParam => "RefParam",
            DataSet::FileContent => "FileContent",
            DataSet::Contact => "Contact",
            DataSet::ParamGroups => "ParamGroups",
            DataSet::SourceFiles => "SourceFiles",
            DataSet::Samples => "Samples",
            DataSet::Software => "Software",
            DataSet::ScanSetting => "ScanSetting",
            DataSet::InstrumentConfiguration => "InstrumentConfiguration",
            DataSet::DataProcessing => "DataProcessing",
            DataSet::Run => "Run",
            DataSet::SpectrumMetaData => "SpectrumMetaData",
            DataSet::SpectrumBinaryMetaData => "SpectrumListBinaryData",
            DataSet::ChromatogramMetaData => "ChromatogramList",
            DataSet::ChromatogramBinaryMetaData => "ChromatogramListBinaryData",
            DataSet::ChromatogramIndex => "ChromatogramIndex",
            DataSet::SpectrumIndex => "SpectrumIndex",
            DataSet::SpectrumMZ => "SpectrumMZ",
            DataSet::SpectrumIntensity => "SpectrumIntensity",
            DataSet::ChomatogramTime => "ChomatogramTime",
            DataSet::ChromatogramIntensity => "ChromatogramIntensity",
            DataSet::FileInformation => "FileInformation",
        }
    }

    /// pwiz `getVariableFor`.
    pub fn from_name(name: &str) -> Option<DataSet> {
        DataSet::ALL.into_iter().find(|d| d.name() == name)
    }
}

/// pwiz `Configuration_mz5`.
#[derive(Clone, Debug)]
pub struct Configuration {
    /// m/z values stored as double (else float).
    pub mz_double: bool,
    /// Intensities (spectra and chromatograms) stored as double.
    pub intensity_double: bool,
    /// Chromatogram times stored as double.
    pub time_double: bool,
    /// pwiz `deflateLvl_` (1 with zlib, else 0); shuffle is on when it is > 0.
    pub deflate_level: u32,
    /// pwiz `doTranslating_`: m/z stored as deltas.
    pub translating: bool,
}

impl Default for Configuration {
    /// pwiz `Configuration_mz5()`: 64-bit, zlib, translating.
    fn default() -> Self {
        Configuration {
            mz_double: true,
            intensity_double: true,
            time_double: true,
            deflate_level: 1,
            translating: true,
        }
    }
}

const SPECTRUM_CHUNK: u64 = 5000;
const CHROMATOGRAM_CHUNK: u64 = 1000;
const SPECTRUM_META_CHUNK: u64 = 2000;
const CVPARAM_CHUNK: u64 = 5000;
const USERPARAM_CHUNK: u64 = 100;
const BUFFER_IN_MB: usize = 8;
const RDCC_SLOTS: usize = 41957;

impl Configuration {
    /// pwiz `Configuration_mz5(const WriteConfig&)`.
    ///
    /// Without zlib pwiz leaves `doTranslating_` uninitialised; the reference build writes
    /// translated (delta) m/z then (see docs/differences/hdf5.md), so this does too.
    pub fn from_write_config(config: &WriteConfig) -> Configuration {
        let bde = &config.binary_encoder;
        let prec = |acc: &str| {
            bde.precision_overrides
                .get(acc)
                .copied()
                .unwrap_or(bde.precision)
                == Precision::Bits64
        };
        let zlib = bde.compression == Compression::Zlib;
        Configuration {
            mz_double: prec(rawbridge_msdata::numcodec::accession::M_Z_ARRAY),
            intensity_double: prec(rawbridge_msdata::numcodec::accession::INTENSITY_ARRAY),
            time_double: prec(rawbridge_msdata::numcodec::accession::TIME_ARRAY),
            deflate_level: if zlib { 1 } else { 0 },
            translating: true,
        }
    }

    /// pwiz `getChunkSizeFor` (0 = contiguous).
    pub fn chunk_size(&self, v: DataSet) -> u64 {
        match v {
            DataSet::SpectrumMZ | DataSet::SpectrumIntensity => SPECTRUM_CHUNK,
            DataSet::ChomatogramTime | DataSet::ChromatogramIntensity => CHROMATOGRAM_CHUNK,
            DataSet::SpectrumMetaData
            | DataSet::SpectrumBinaryMetaData
            | DataSet::SpectrumIndex
                if self.deflate_level > 0 =>
            {
                SPECTRUM_META_CHUNK
            }
            DataSet::CVParam if self.deflate_level > 0 => CVPARAM_CHUNK,
            DataSet::UserParam if self.deflate_level > 0 => USERPARAM_CHUNK,
            _ => 0,
        }
    }

    /// pwiz `getBufferSizeFor` (0 = unbuffered).
    pub fn buffer_size(&self, v: DataSet) -> usize {
        let chunks_in_buffer = (BUFFER_IN_MB * 1024 * 1024 / 8) / SPECTRUM_CHUNK as usize;
        match v {
            DataSet::SpectrumMZ | DataSet::SpectrumIntensity => {
                SPECTRUM_CHUNK as usize * (chunks_in_buffer / 4)
            }
            DataSet::ChomatogramTime | DataSet::ChromatogramIntensity => {
                CHROMATOGRAM_CHUNK as usize * 10
            }
            _ => 0,
        }
    }

    /// Memory/file type of the numeric datasets (pwiz `getDataTypeFor`).
    #[cfg(feature = "hdf5-c-write")]
    fn numeric_type(&self, v: DataSet) -> hdf5_sys::h5i::hid_t {
        let double = match v {
            DataSet::SpectrumMZ => self.mz_double,
            DataSet::SpectrumIntensity | DataSet::ChromatogramIntensity => self.intensity_double,
            DataSet::ChomatogramTime => self.time_double,
            _ => true,
        };
        if double {
            h5::t_double()
        } else {
            h5::t_float()
        }
    }
}

/// pwiz `Translator_mz5::translateMZ`: m/z to deltas.
pub fn translate_mz(mz: &mut [f64]) {
    let mut s = 0.0;
    for v in mz.iter_mut() {
        *v -= s;
        s += *v;
    }
}

/// pwiz `Translator_mz5::reverseTranslateMZ`.
pub fn reverse_translate_mz(mz: &mut [f64]) {
    let mut s = 0.0;
    for v in mz.iter_mut() {
        *v += s;
        s = *v;
    }
}

/// pwiz `Connection_mz5` opened `ReadOnly`.
pub struct ConnectionRead {
    file: H5File,
    /// pwiz `Configuration_mz5` (only `translating` is read from the file).
    pub config: Configuration,
    /// Datasets present and their sizes (pwiz `fields_`).
    pub fields: BTreeMap<DataSet, u64>,
    /// pwiz `fileInfo_`.
    pub file_info: FileInformationMZ5,
    open: BTreeMap<DataSet, H5Dataset>,
}

impl ConnectionRead {
    /// pwiz `Connection_mz5(filename, ReadOnly)` + `readFile()`.
    pub fn open(path: &str) -> Result<ConnectionRead> {
        let file = H5File::open(path, Some((BUFFER_IN_MB * 1024 * 1024, RDCC_SLOTS)))?;
        let mut c = ConnectionRead {
            file,
            config: Configuration::default(),
            fields: BTreeMap::new(),
            file_info: FileInformationMZ5::default(),
            open: BTreeMap::new(),
        };
        for name in c.file.root_names()? {
            if let Some(v) = DataSet::from_name(&name) {
                let d = c.file.dataset(&name)?;
                c.fields.insert(v, d.len());
            }
        }
        if let Some(&n) = c.fields.get(&DataSet::FileInformation) {
            let fi: Vec<FileInformationMZ5> = c
                .read_values(DataSet::FileInformation)?
                .iter()
                .map(|v| {
                    let u = |name| Value::uint(v.member(name), u16::MAX as u64) as u16;
                    FileInformationMZ5 {
                        major_version: u("majorVersion"),
                        minor_version: u("minorVersion"),
                        did_filtering: u("didFiltering"),
                        delta_mz: u("deltaMZ"),
                        translate_inten: u("translateInten"),
                    }
                })
                .collect();
            if n == 1
                && fi[0].major_version == MZ5_FILE_MAJOR_VERSION
                && fi[0].minor_version == MZ5_FILE_MINOR_VERSION
            {
                c.config.translating = fi[0].delta_mz != 0 && fi[0].translate_inten != 0;
            }
            if let Some(f) = fi.first() {
                c.file_info = *f;
            }
        } else if !c.fields.contains_key(&DataSet::Run) {
            return Err(Error::Malformed(
                "Connection_mz5::constructor(): given file is no mz5 file.".into(),
            ));
        }
        Ok(c)
    }

    /// pwiz `readDataSet`: every element of a dataset, decoded (variable-length members
    /// resolved). Empty when the file has no such dataset.
    pub fn read_values(&self, v: DataSet) -> Result<Vec<Value>> {
        if !self.fields.contains_key(&v) {
            return Ok(Vec::new());
        }
        let d = self.file.dataset(v.name())?;
        d.read_values(&self.file)
            .map_err(|e| Error::Malformed(format!("[Connection_mz5] dataset {}: {e}", v.name())))
    }

    /// pwiz `getData`: values `[start, end)` of a numeric dataset as doubles, reverse
    /// translated for m/z when the file is translated.
    pub fn get_data(&mut self, v: DataSet, start: u64, end: u64) -> Result<Vec<f64>> {
        let n = end.saturating_sub(start);
        if n == 0 {
            return Ok(Vec::new());
        }
        if !self.open.contains_key(&v) {
            let d = self.file.dataset(v.name())?;
            self.open.insert(v, d);
        }
        let mut data = self.open[&v].read_f64(start, n)?;
        if v == DataSet::SpectrumMZ && self.config.translating {
            reverse_translate_mz(&mut data);
        }
        Ok(data)
    }
}

/// pwiz `Connection_mz5` opened for writing (`RemoveAndCreate`).
#[cfg(feature = "hdf5-c-write")]
pub struct Connection {
    file: File,
    pub config: Configuration,
    pub types: Types,
    open: BTreeMap<DataSet, Dataset>,
    buffers: BTreeMap<DataSet, Vec<f64>>,
}

#[cfg(feature = "hdf5-c-write")]
impl Connection {
    /// pwiz `Connection_mz5(filename, RemoveAndCreate, config)`.
    pub fn create(path: &str, config: Configuration) -> Result<Connection> {
        let file = File::create(path, 0, None, 0.75).map_err(|_| {
            Error::Io(std::io::Error::other(format!(
                "[Connection_mz5] could not create {path}"
            )))
        })?;
        Ok(Connection {
            file,
            config,
            types: Types::new()?,
            open: BTreeMap::new(),
            buffers: BTreeMap::new(),
        })
    }

    fn create_dataset(
        &self,
        v: DataSet,
        t: hdf5_sys::h5i::hid_t,
        size: u64,
        max: Option<u64>,
    ) -> Result<Dataset> {
        let chunk = self.config.chunk_size(v);
        let dcpl = if chunk != 0 {
            DatasetCreate {
                chunk: Some(chunk.min(max.unwrap_or(u64::MAX))),
                shuffle: self.config.deflate_level > 0,
                deflate: (self.config.deflate_level > 0).then_some(self.config.deflate_level),
                fletcher32: false,
            }
        } else {
            DatasetCreate::default()
        };
        self.file.create_dataset(v.name(), t, size, max, &dcpl)
    }

    /// pwiz `createAndWrite1DDataSet` for a slice of `n` structs of memory type `t`.
    ///
    /// # Safety
    /// `data` must point to `n` elements of memory type `t`.
    pub unsafe fn create_and_write(
        &self,
        v: DataSet,
        t: hdf5_sys::h5i::hid_t,
        n: usize,
        data: *const c_void,
    ) -> Result<()> {
        if n == 0 {
            return Ok(());
        }
        let d = self.create_dataset(v, t, n as u64, Some(n as u64))?;
        unsafe { d.write_raw(t, 0, n as u64, data) }
    }

    /// pwiz `extendData`: append doubles to a growing numeric dataset (buffered).
    pub fn extend_data(&mut self, data: &[f64], v: DataSet) -> Result<()> {
        if !self.open.contains_key(&v) {
            let t = self.config.numeric_type(v);
            let d = self.create_dataset(v, t, 0, None)?;
            self.open.insert(v, d);
        }
        let bs = self.config.buffer_size(v);
        if bs == 0 {
            return self.extend_and_write(v, data);
        }
        let mut buf = self.buffers.remove(&v).unwrap_or_default();
        let mut ci = 0;
        while ci < data.len() {
            let l = bs - buf.len();
            let ni = ci + l.min(data.len() - ci);
            buf.extend_from_slice(&data[ci..ni]);
            if buf.len() == bs {
                self.extend_and_write(v, &buf)?;
                buf.clear();
            }
            ci = ni;
        }
        self.buffers.insert(v, buf);
        Ok(())
    }

    fn extend_and_write(&mut self, v: DataSet, data: &[f64]) -> Result<()> {
        let d = self.open.get_mut(&v).expect("dataset created");
        let full = d.size();
        d.extend(full + data.len() as u64)?;
        unsafe {
            d.write_raw(
                h5::t_double(),
                full,
                data.len() as u64,
                data.as_ptr() as *const c_void,
            )
        }
    }

    /// pwiz `close()`: flush the buffers and the file.
    pub fn close(mut self) -> Result<()> {
        let pending: Vec<DataSet> = self.buffers.keys().copied().collect();
        for v in pending {
            let buf = self.buffers.remove(&v).unwrap_or_default();
            if !buf.is_empty() {
                self.extend_and_write(v, &buf)?;
            }
        }
        self.open.clear();
        self.file.flush()
    }
}
