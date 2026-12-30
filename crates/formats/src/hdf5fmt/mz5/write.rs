// Ported from ProteoWizard pwiz/data/msdata/mz5/ReferenceWrite_mz5.cpp, the writing
// constructors of pwiz/data/msdata/mz5/Datastructures_mz5.cpp and
// pwiz/data/msdata/Serializer_mz5.cpp (write) at ed8dc8a (Apache-2.0). See NOTICE.

//! mz5 writer (pwiz `ReferenceWrite_mz5::writeTo`).
//!
//! What pwiz's mz5 format keeps, and therefore what this writer keeps:
//! - only the m/z + intensity arrays of spectra and the time + intensity arrays of
//!   chromatograms (other arrays are dropped), stored in four shared datasets with
//!   cumulative end indices in `SpectrumIndex`/`ChromatogramIndex`;
//! - cvParam values up to 127 bytes and userParam name/value/type up to 255/127/63 bytes;
//! - no scanSettings params, only the isolation window of products, and only the param
//!   groups that something references;
//! - precursor/scan `spectrumRef`s only to spectra written before them.

use super::connection::{Configuration, Connection, DataSet, translate_mz};
use super::types::*;
use rawbridge_msdata::io::{Error, Progress, Result, WriteConfig};
use rawbridge_msdata::model::cv::{CVID, cv_term_info};
use rawbridge_msdata::model::*;
use std::any::Any;
use std::collections::HashMap;
use std::ffi::{CString, c_char, c_void};

/// Owner of the C strings and variable-length arrays the HDF5 buffers point into.
#[derive(Default)]
struct Arena {
    strings: Vec<CString>,
    blobs: Vec<Box<dyn Any>>,
}

impl Arena {
    /// pwiz `strcpyi`/`c_string` (text after an embedded NUL is lost, as in C).
    fn s(&mut self, v: &str) -> *mut c_char {
        let b = v.as_bytes();
        let b = &b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())];
        let c = CString::new(b).expect("no interior NUL");
        let p = c.as_ptr() as *mut c_char;
        self.strings.push(c);
        p
    }

    fn list<T: 'static>(&mut self, v: Vec<T>) -> Hvl {
        if v.is_empty() {
            return Hvl::default();
        }
        let b: Box<[T]> = v.into_boxed_slice();
        let h = Hvl {
            len: b.len(),
            p: b.as_ptr() as *mut c_void,
        };
        self.blobs.push(Box::new(b));
        h
    }
}

/// `pwiz::cv` helpers: name, prefix and numeric accession of a term.
fn cv_ref(cvid: CVID, arena: &mut Arena) -> CVRefMZ5 {
    let info = cv_term_info(cvid);
    let id = info.id;
    let (prefix, acc) = match id.find(':') {
        Some(f) => (&id[..f], Some(&id[f + 1..])),
        None => (id, None),
    };
    // sscanf("%lu"): leading digits; ULONG_MAX - 1 when there is no ':'
    let accession = match acc {
        Some(a) => {
            let digits: String = a.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits
                .parse::<u64>()
                .map(|v| v as u32)
                .unwrap_or(NO_REF - 1)
        }
        None => NO_REF - 1,
    };
    CVRefMZ5 {
        name: arena.s(info.name),
        prefix: arena.s(prefix),
        accession,
    }
}

/// pwiz `ReferenceWrite_mz5`.
struct RefWrite<'a> {
    msd: &'a MSData,
    arena: Arena,
    cvrefs: Vec<CVRefMZ5>,
    cv_map: HashMap<CVID, u32>,
    param_groups: Vec<ParamGroupMZ5>,
    pg_map: HashMap<String, u32>,
    source_files: Vec<SourceFileMZ5>,
    sf_map: HashMap<String, u32>,
    samples: Vec<SampleMZ5>,
    sample_map: HashMap<String, u32>,
    software: Vec<SoftwareMZ5>,
    sw_map: HashMap<String, u32>,
    scan_settings: Vec<ScanSettingMZ5>,
    ss_map: HashMap<String, u32>,
    instruments: Vec<InstrumentConfigurationMZ5>,
    ic_map: HashMap<String, u32>,
    data_processing: Vec<DataProcessingMZ5>,
    dp_map: HashMap<String, u32>,
    cv_params: Vec<CVParamMZ5>,
    usr_params: Vec<UserParamMZ5>,
    ref_params: Vec<RefMZ5>,
    spectrum_map: HashMap<String, u32>,
    cont_vocab: Vec<ContVocabMZ5>,
    file_content: Vec<ParamListMZ5>,
    contacts: Vec<ParamListMZ5>,
    runs: Vec<RunMZ5>,
}

fn find<T>(list: &[std::sync::Arc<T>], pred: impl Fn(&T) -> bool) -> Option<&T> {
    list.iter().map(|a| a.as_ref()).find(|t| pred(t))
}

impl<'a> RefWrite<'a> {
    /// pwiz `ReferenceWrite_mz5(msd)`: registers the file-level objects in list order.
    fn new(msd: &'a MSData) -> RefWrite<'a> {
        let mut w = RefWrite {
            msd,
            arena: Arena::default(),
            cvrefs: Vec::new(),
            cv_map: HashMap::new(),
            param_groups: Vec::new(),
            pg_map: HashMap::new(),
            source_files: Vec::new(),
            sf_map: HashMap::new(),
            samples: Vec::new(),
            sample_map: HashMap::new(),
            software: Vec::new(),
            sw_map: HashMap::new(),
            scan_settings: Vec::new(),
            ss_map: HashMap::new(),
            instruments: Vec::new(),
            ic_map: HashMap::new(),
            data_processing: Vec::new(),
            dp_map: HashMap::new(),
            cv_params: Vec::new(),
            usr_params: Vec::new(),
            ref_params: Vec::new(),
            spectrum_map: HashMap::new(),
            cont_vocab: Vec::new(),
            file_content: Vec::new(),
            contacts: Vec::new(),
            runs: Vec::new(),
        };
        for sf in &msd.file_description.source_file_ptrs {
            w.source_file_id(sf);
        }
        for s in &msd.sample_ptrs {
            w.sample_id(s);
        }
        for s in &msd.software_ptrs {
            w.software_id(s);
        }
        for dp in &msd.data_processing_ptrs {
            w.data_processing_id(dp);
        }
        for ss in &msd.scan_settings_ptrs {
            w.scan_setting_id(ss);
        }
        for ic in &msd.instrument_configuration_ptrs {
            w.instrument_id(ic);
        }
        for cv in &msd.cvs {
            let c = ContVocabMZ5 {
                uri: w.arena.s(&cv.uri),
                fullname: w.arena.s(&cv.full_name),
                id: w.arena.s(&cv.id),
                version: w.arena.s(&cv.version),
            };
            w.cont_vocab.push(c);
        }
        let fc = &msd.file_description.file_content.params;
        if !fc.empty() {
            let pl = w.param_list(fc);
            w.file_content.push(pl);
        }
        for c in &msd.file_description.contacts {
            let pl = w.param_list(&c.params);
            w.contacts.push(pl);
        }
        let run = w.run(&msd.run, &msd.id, &msd.accession);
        w.runs.push(run);
        w
    }

    /// pwiz `getCVRefId`.
    fn cv_ref_id(&mut self, cvid: CVID) -> u32 {
        if let Some(&i) = self.cv_map.get(&cvid) {
            return i;
        }
        let i = self.cvrefs.len() as u32;
        let r = cv_ref(cvid, &mut self.arena);
        self.cvrefs.push(r);
        self.cv_map.insert(cvid, i);
        i
    }

    /// pwiz `ParamListMZ5(cv, user, groups, wref)` (`getIndizes`).
    fn param_list(&mut self, pc: &ParamContainer) -> ParamListMZ5 {
        let mut pl = ParamListMZ5::default();
        if !pc.cv_params.is_empty() {
            pl.cv_start = self.cv_params.len() as u32;
            for p in &pc.cv_params {
                let t = self.cv_ref_id(p.cvid);
                let u = self.cv_ref_id(p.units);
                self.cv_params.push(CVParamMZ5 {
                    value: fixed::<CVL>(&p.value),
                    type_cv_ref_id: t,
                    unit_cv_ref_id: u,
                });
            }
            pl.cv_end = self.cv_params.len() as u32;
        }
        if !pc.user_params.is_empty() {
            pl.usr_start = self.usr_params.len() as u32;
            for p in &pc.user_params {
                let u = self.cv_ref_id(p.units);
                self.usr_params.push(UserParamMZ5 {
                    name: fixed::<USRNL>(&p.name),
                    value: fixed::<USRVL>(&p.value),
                    type_: fixed::<USRTL>(&p.type_),
                    unit_cv_ref_id: u,
                });
            }
            pl.usr_end = self.usr_params.len() as u32;
        }
        if !pc.param_group_ptrs.is_empty() {
            let ids: Vec<u32> = pc
                .param_group_ptrs
                .iter()
                .map(|g| self.param_group_id(g))
                .collect();
            pl.ref_start = self.ref_params.len() as u32;
            self.ref_params
                .extend(ids.into_iter().map(|ref_id| RefMZ5 { ref_id }));
            pl.ref_end = self.ref_params.len() as u32;
        }
        pl
    }

    fn param_lists<'b>(&mut self, pcs: impl Iterator<Item = &'b ParamContainer>) -> Hvl {
        let v: Vec<ParamListMZ5> = pcs.map(|pc| self.param_list(pc)).collect();
        self.arena.list(v)
    }

    /// pwiz `getParamGroupId` (content from the MSData list when the id is there).
    fn param_group_id(&mut self, pg: &ParamGroup) -> u32 {
        if let Some(&i) = self.pg_map.get(&pg.id) {
            return i;
        }
        let msd = self.msd;
        let pg = find(&msd.param_group_ptrs, |g| g.id == pg.id).unwrap_or(pg);
        // reserve the slot first so that nested references cannot take it
        let i = self.param_groups.len() as u32;
        self.pg_map.insert(pg.id.clone(), i);
        self.param_groups.push(ParamGroupMZ5 {
            id: std::ptr::null_mut(),
            params: ParamListMZ5::default(),
        });
        let params = self.param_list(&pg.params);
        let id = self.arena.s(&pg.id);
        self.param_groups[i as usize] = ParamGroupMZ5 { id, params };
        i
    }

    fn source_file_id(&mut self, sf: &SourceFile) -> u32 {
        if let Some(&i) = self.sf_map.get(&sf.id) {
            return i;
        }
        let msd = self.msd;
        let sf = find(&msd.file_description.source_file_ptrs, |s| s.id == sf.id).unwrap_or(sf);
        let params = self.param_list(&sf.params);
        let v = SourceFileMZ5 {
            id: self.arena.s(&sf.id),
            location: self.arena.s(&sf.location),
            name: self.arena.s(&sf.name),
            params,
        };
        let i = self.source_files.len() as u32;
        self.sf_map.insert(sf.id.clone(), i);
        self.source_files.push(v);
        i
    }

    fn sample_id(&mut self, s: &Sample) -> u32 {
        if let Some(&i) = self.sample_map.get(&s.id) {
            return i;
        }
        let msd = self.msd;
        let s = find(&msd.sample_ptrs, |x| x.id == s.id).unwrap_or(s);
        let params = self.param_list(&s.params);
        let v = SampleMZ5 {
            id: self.arena.s(&s.id),
            name: self.arena.s(&s.name),
            params,
        };
        let i = self.samples.len() as u32;
        self.sample_map.insert(s.id.clone(), i);
        self.samples.push(v);
        i
    }

    fn software_id(&mut self, s: &Software) -> u32 {
        if let Some(&i) = self.sw_map.get(&s.id) {
            return i;
        }
        let msd = self.msd;
        let s = find(&msd.software_ptrs, |x| x.id == s.id).unwrap_or(s);
        let params = self.param_list(&s.params);
        let v = SoftwareMZ5 {
            id: self.arena.s(&s.id),
            version: self.arena.s(&s.version),
            params,
        };
        let i = self.software.len() as u32;
        self.sw_map.insert(s.id.clone(), i);
        self.software.push(v);
        i
    }

    /// pwiz `ScanSettingMZ5(scanSettings)`: no params (pwiz stores an empty list).
    fn scan_setting_id(&mut self, ss: &ScanSettings) -> u32 {
        if let Some(&i) = self.ss_map.get(&ss.id) {
            return i;
        }
        let msd = self.msd;
        let ss = find(&msd.scan_settings_ptrs, |x| x.id == ss.id).unwrap_or(ss);
        let refs: Vec<RefMZ5> = ss
            .source_file_ptrs
            .iter()
            .map(|sf| RefMZ5 {
                ref_id: self.source_file_id(sf),
            })
            .collect();
        let source_file_ids = self.arena.list(refs);
        let targets: Vec<ParamListMZ5> = ss
            .targets
            .iter()
            .map(|t| self.param_list(&t.params))
            .collect();
        let targets = self.arena.list(targets);
        let v = ScanSettingMZ5 {
            id: self.arena.s(&ss.id),
            params: ParamListMZ5::default(),
            source_file_ids,
            targets,
        };
        let i = self.scan_settings.len() as u32;
        self.ss_map.insert(ss.id.clone(), i);
        self.scan_settings.push(v);
        i
    }

    /// pwiz `ComponentsMZ5(componentList)`: sources, analyzers and detectors, each in
    /// list order.
    fn components(&mut self, cl: &ComponentList) -> ComponentsMZ5 {
        let s = cl.len();
        let mut j = 0;
        let (mut try_s, mut try_a, mut try_d) = (true, true, true);
        let (mut sources, mut analyzers, mut detectors) = (Vec::new(), Vec::new(), Vec::new());
        let mut i = 0;
        while i < s && j < s {
            if try_s && j < s {
                match cl.source(i) {
                    Ok(c) => {
                        let params = self.param_list(&c.params);
                        sources.push(ComponentMZ5 {
                            params,
                            order: c.order as u32,
                        });
                        j += 1;
                    }
                    Err(_) => try_s = false,
                }
            }
            if try_a && j < s {
                match cl.analyzer(i) {
                    Ok(c) => {
                        let params = self.param_list(&c.params);
                        analyzers.push(ComponentMZ5 {
                            params,
                            order: c.order as u32,
                        });
                        j += 1;
                    }
                    Err(_) => try_a = false,
                }
            }
            if try_d && j < s {
                match cl.detector(i) {
                    Ok(c) => {
                        let params = self.param_list(&c.params);
                        detectors.push(ComponentMZ5 {
                            params,
                            order: c.order as u32,
                        });
                        j += 1;
                    }
                    Err(_) => try_d = false,
                }
            }
            i += 1;
        }
        ComponentsMZ5 {
            sources: self.arena.list(sources),
            analyzers: self.arena.list(analyzers),
            detectors: self.arena.list(detectors),
        }
    }

    fn instrument_id(&mut self, ic: &InstrumentConfiguration) -> u32 {
        if let Some(&i) = self.ic_map.get(&ic.id) {
            return i;
        }
        let msd = self.msd;
        let ic = find(&msd.instrument_configuration_ptrs, |x| x.id == ic.id).unwrap_or(ic);
        let params = self.param_list(&ic.params);
        let components = self.components(&ic.component_list);
        let scan_setting_ref_id = RefMZ5 {
            ref_id: match &ic.scan_settings_ptr {
                Some(ss) => self.scan_setting_id(ss),
                None => NO_REF,
            },
        };
        let software_ref_id = RefMZ5 {
            ref_id: match &ic.software_ptr {
                Some(s) => self.software_id(s),
                None => NO_REF,
            },
        };
        let v = InstrumentConfigurationMZ5 {
            id: self.arena.s(&ic.id),
            params,
            components,
            scan_setting_ref_id,
            software_ref_id,
        };
        let i = self.instruments.len() as u32;
        self.ic_map.insert(ic.id.clone(), i);
        self.instruments.push(v);
        i
    }

    fn data_processing_id(&mut self, dp: &DataProcessing) -> u32 {
        if let Some(&i) = self.dp_map.get(&dp.id) {
            return i;
        }
        let msd = self.msd;
        let dp = find(&msd.data_processing_ptrs, |x| x.id == dp.id).unwrap_or(dp);
        let methods: Vec<ProcessingMethodMZ5> = dp
            .processing_methods
            .iter()
            .map(|pm| {
                let params = self.param_list(&pm.params);
                let software_ref_id = RefMZ5 {
                    ref_id: match &pm.software_ptr {
                        Some(s) => self.software_id(s),
                        None => NO_REF,
                    },
                };
                ProcessingMethodMZ5 {
                    params,
                    software_ref_id,
                    order: pm.order as u32,
                }
            })
            .collect();
        let methods = self.arena.list(methods);
        let v = DataProcessingMZ5 {
            id: self.arena.s(&dp.id),
            methods,
        };
        let i = self.data_processing.len() as u32;
        self.dp_map.insert(dp.id.clone(), i);
        self.data_processing.push(v);
        i
    }

    fn dp_ref(&mut self, dp: &Option<DataProcessingPtr>) -> RefMZ5 {
        RefMZ5 {
            ref_id: match dp {
                Some(d) => self.data_processing_id(d),
                None => NO_REF,
            },
        }
    }

    fn sf_ref(&mut self, sf: &Option<SourceFilePtr>) -> RefMZ5 {
        RefMZ5 {
            ref_id: match sf {
                Some(s) => self.source_file_id(s),
                None => NO_REF,
            },
        }
    }

    /// pwiz `RefMZ5(spectrumID, wref)`: index of an already written spectrum.
    fn spectrum_ref(&self, id: &str) -> RefMZ5 {
        RefMZ5 {
            ref_id: if id.is_empty() {
                NO_REF
            } else {
                self.spectrum_map.get(id).copied().unwrap_or(NO_REF)
            },
        }
    }

    /// pwiz `PrecursorMZ5(precursor)`.
    fn precursor(&mut self, p: &Precursor) -> PrecursorMZ5 {
        let params = self.param_list(&p.params);
        let activation = self.param_list(&p.activation.params);
        let isolation_window = self.param_list(&p.isolation_window.params);
        let selected_ions = self.param_lists(p.selected_ions.iter().map(|s| &s.params));
        let spectrum_ref_id = self.spectrum_ref(&p.spectrum_id);
        let source_file_ref_id = self.sf_ref(&p.source_file_ptr);
        PrecursorMZ5 {
            external_spectrum_id: self.arena.s(&p.external_spectrum_id),
            params,
            activation,
            isolation_window,
            selected_ions,
            spectrum_ref_id,
            source_file_ref_id,
        }
    }

    /// pwiz `RunMZ5(run, fid, facc)`.
    fn run(&mut self, run: &Run, fid: &str, facc: &str) -> RunMZ5 {
        let params = self.param_list(&run.params);
        let sdp = run
            .spectrum_list_ptr
            .as_ref()
            .and_then(|l| l.data_processing_ptr());
        let default_spectrum_dp = self.dp_ref(&sdp);
        let cdp = run
            .chromatogram_list_ptr
            .as_ref()
            .and_then(|l| l.data_processing_ptr());
        let default_chromatogram_dp = self.dp_ref(&cdp);
        let default_instrument = RefMZ5 {
            ref_id: match &run.default_instrument_configuration_ptr {
                Some(ic) => self.instrument_id(ic),
                None => NO_REF,
            },
        };
        let source_file = self.sf_ref(&run.default_source_file_ptr);
        let sample = RefMZ5 {
            ref_id: match &run.sample_ptr {
                Some(s) => self.sample_id(s),
                None => NO_REF,
            },
        };
        RunMZ5 {
            id: self.arena.s(&run.id),
            start_time_stamp: self.arena.s(&run.start_time_stamp),
            fid: self.arena.s(fid),
            facc: self.arena.s(facc),
            params,
            default_spectrum_dp,
            default_chromatogram_dp,
            default_instrument,
            source_file,
            sample,
        }
    }

    /// pwiz `SpectrumMZ5(spectrum)`.
    fn spectrum(&mut self, s: &Spectrum) -> SpectrumMZ5 {
        self.spectrum_map
            .entry(s.identity.id.clone())
            .or_insert(s.identity.index as u32);
        let data_processing_ref_id = self.dp_ref(&s.data_processing_ptr);
        let source_file_ref_id = self.sf_ref(&s.source_file_ptr);
        let params = self.param_list(&s.params);
        // ScansMZ5
        let sl_params = self.param_list(&s.scan_list.params);
        let scans: Vec<ScanMZ5> = s
            .scan_list
            .scans
            .iter()
            .map(|scan| {
                let params = self.param_list(&scan.params);
                let wins: Vec<ParamListMZ5> = scan
                    .scan_windows
                    .iter()
                    .map(|w| self.param_list(&w.params))
                    .collect();
                let scan_windows = self.arena.list(wins);
                let instrument_configuration_ref_id = RefMZ5 {
                    ref_id: match &scan.instrument_configuration_ptr {
                        Some(ic) => self.instrument_id(ic),
                        None => NO_REF,
                    },
                };
                let source_file_ref_id = self.sf_ref(&scan.source_file_ptr);
                let spectrum_ref_id = self.spectrum_ref(&scan.spectrum_id);
                ScanMZ5 {
                    external_spectrum_id: self.arena.s(&scan.external_spectrum_id),
                    params,
                    scan_windows,
                    instrument_configuration_ref_id,
                    source_file_ref_id,
                    spectrum_ref_id,
                }
            })
            .collect();
        let scans = self.arena.list(scans);
        let precursors: Vec<PrecursorMZ5> =
            s.precursors.iter().map(|p| self.precursor(p)).collect();
        let precursors = self.arena.list(precursors);
        let products: Vec<ParamListMZ5> = s
            .products
            .iter()
            .map(|p| self.param_list(&p.isolation_window.params))
            .collect();
        let products = self.arena.list(products);
        SpectrumMZ5 {
            id: self.arena.s(&s.identity.id),
            spot_id: self.arena.s(&s.identity.spot_id),
            params,
            scan_list: ScansMZ5 {
                params: sl_params,
                scans,
            },
            precursors,
            products,
            data_processing_ref_id,
            source_file_ref_id,
            index: s.identity.index as u32,
        }
    }

    /// pwiz `ChromatogramMZ5(chromatogram)`.
    fn chromatogram(&mut self, c: &Chromatogram) -> ChromatogramMZ5 {
        let params = self.param_list(&c.params);
        let precursor = self.precursor(&c.precursor);
        let product_isolation_window = self.param_list(&c.product.isolation_window.params);
        let data_processing_ref_id = self.dp_ref(&c.data_processing_ptr);
        ChromatogramMZ5 {
            id: self.arena.s(&c.identity.id),
            params,
            precursor,
            product_isolation_window,
            data_processing_ref_id,
            index: c.identity.index as u32,
        }
    }

    /// pwiz `BinaryDataMZ5(x, y)`.
    fn binary_data(&mut self, x: &BinaryDataArray, y: &BinaryDataArray) -> BinaryDataMZ5 {
        let x_dp = self.dp_ref(&x.data_processing_ptr);
        let y_dp = self.dp_ref(&y.data_processing_ptr);
        let x_params = self.param_list(&x.params);
        let y_params = self.param_list(&y.params);
        BinaryDataMZ5 {
            x_params,
            y_params,
            x_dp,
            y_dp,
        }
    }
}

/// pwiz `readAndWriteChromatograms`.
fn write_chromatograms(
    w: &mut RefWrite,
    conn: &mut Connection,
    progress: &mut dyn Progress,
    continue_on_error: bool,
    log: &mut dyn FnMut(&str),
) -> Result<bool> {
    let Some(cl) = w
        .msd
        .run
        .chromatogram_list_ptr
        .as_ref()
        .filter(|l| l.size() > 0)
    else {
        return Ok(true);
    };
    let mut meta = Vec::new();
    let mut bins = Vec::new();
    let mut index: Vec<u32> = Vec::with_capacity(cl.size());
    let mut acc: u32 = 0;
    let mut ok = true;
    for i in 0..cl.size() {
        if !progress.update(i, cl.size(), "writing chromatograms") {
            ok = false;
            break;
        }
        let c = match cl.chromatogram(i, true) {
            Ok(c) => c,
            Err(e) if continue_on_error => {
                let id = cl
                    .chromatogram_identity(i)
                    .map(|c| c.id.clone())
                    .unwrap_or_default();
                log(&format!("Skipping chromatogram {i} \"{id}\": {e}"));
                continue;
            }
            Err(e) => return Err(e.into()),
        };
        meta.push(w.chromatogram(&c));
        match (c.get_time_array(), c.get_intensity_array()) {
            (Some(t), Some(y)) => {
                bins.push(w.binary_data(&t, &y));
                if !y.data.is_empty() {
                    if t.data.len() != y.data.len() {
                        return Err(Error::Malformed(format!(
                            "[mz5] chromatogram {i}: time and intensity arrays differ in length ({} and {})",
                            t.data.len(),
                            y.data.len()
                        )));
                    }
                    acc = acc.wrapping_add(y.data.len() as u32);
                    conn.extend_data(&t.data, DataSet::ChomatogramTime)?;
                    conn.extend_data(&y.data, DataSet::ChromatogramIntensity)?;
                }
            }
            _ => bins.push(BinaryDataMZ5::default()),
        }
        index.push(acc);
    }
    unsafe {
        conn.create_and_write(
            DataSet::ChromatogramIndex,
            crate::hdf5fmt::h5::t_ulong(),
            index.len(),
            index.as_ptr() as *const c_void,
        )?;
        conn.create_and_write(
            DataSet::ChromatogramMetaData,
            conn.types.chromatogram.id(),
            meta.len(),
            meta.as_ptr() as *const c_void,
        )?;
        conn.create_and_write(
            DataSet::ChromatogramBinaryMetaData,
            conn.types.binary_data.id(),
            bins.len(),
            bins.as_ptr() as *const c_void,
        )?;
    }
    Ok(ok)
}

/// pwiz `readAndWriteSpectra`.
fn write_spectra(
    w: &mut RefWrite,
    conn: &mut Connection,
    progress: &mut dyn Progress,
    continue_on_error: bool,
    threads: usize,
    log: &mut dyn FnMut(&str),
) -> Result<bool> {
    let Some(sl) = w.msd.run.spectrum_list_ptr.as_ref() else {
        return Ok(true);
    };
    let mut meta = Vec::new();
    let mut bins = Vec::new();
    let mut index: Vec<u32> = Vec::with_capacity(sl.size());
    let mut acc: u32 = 0;
    let mut ok = true;
    rawbridge_msdata::model::workers::with_spectra(
        sl.as_ref(),
        threads,
        |s| s,
        |get| -> Result<()> {
            for i in 0..sl.size() {
                if !progress.update(i, sl.size(), "writing spectra") {
                    ok = false;
                    break;
                }
                let s = match get(i) {
                    Ok(s) => s,
                    Err(e) if continue_on_error => {
                        let id = sl
                            .make_spectrum_identity(i)
                            .map(|s| s.id)
                            .unwrap_or_default();
                        log(&format!("Skipping spectrum {i} \"{id}\": {e}"));
                        continue;
                    }
                    Err(e) => return Err(e.into()),
                };
                meta.push(w.spectrum(&s));
                sl.written(i);
                match (s.get_mz_array(), s.get_intensity_array()) {
                    (Some(x), Some(y)) => {
                        bins.push(w.binary_data(&x, &y));
                        if !x.data.is_empty() {
                            if x.data.len() != y.data.len() {
                                return Err(Error::Malformed(format!(
                                    "[mz5] spectrum {i}: m/z and intensity arrays differ in length ({} and {})",
                                    x.data.len(),
                                    y.data.len()
                                )));
                            }
                            let mut mz = x.data.clone();
                            if conn.config.translating {
                                translate_mz(&mut mz);
                            }
                            acc = acc.wrapping_add(mz.len() as u32);
                            conn.extend_data(&mz, DataSet::SpectrumMZ)?;
                            conn.extend_data(&y.data, DataSet::SpectrumIntensity)?;
                        }
                    }
                    _ => bins.push(BinaryDataMZ5::default()),
                }
                index.push(acc);
            }
            Ok(())
        },
    )?;
    unsafe {
        conn.create_and_write(
            DataSet::SpectrumIndex,
            crate::hdf5fmt::h5::t_ulong(),
            index.len(),
            index.as_ptr() as *const c_void,
        )?;
        conn.create_and_write(
            DataSet::SpectrumMetaData,
            conn.types.spectrum.id(),
            meta.len(),
            meta.as_ptr() as *const c_void,
        )?;
        conn.create_and_write(
            DataSet::SpectrumBinaryMetaData,
            conn.types.binary_data.id(),
            bins.len(),
            bins.as_ptr() as *const c_void,
        )?;
    }
    Ok(ok)
}

/// Writes `msd` as mz5 to `path` (pwiz `Serializer_mz5::write`).
pub fn write_mz5(
    msd: &MSData,
    path: &str,
    config: &WriteConfig,
    progress: &mut dyn Progress,
) -> Result<()> {
    write_mz5_with_log(msd, path, config, progress, &mut |m| eprintln!("{m}"))
}

/// [`write_mz5`] with a sink for the "Skipping ..." lines of `--continueOnError`.
pub fn write_mz5_with_log(
    msd: &MSData,
    path: &str,
    config: &WriteConfig,
    progress: &mut dyn Progress,
    log: &mut dyn FnMut(&str),
) -> Result<()> {
    let mut w = RefWrite::new(msd);
    let mut conn = Connection::create(path, Configuration::from_write_config(config))?;
    let cont = config.continue_on_error;
    if write_chromatograms(&mut w, &mut conn, progress, cont, log)?
        && write_spectra(
            &mut w,
            &mut conn,
            progress,
            cont,
            config.worker_threads,
            log,
        )?
    {
        let t = &conn.types;
        let fi = [FileInformationMZ5 {
            major_version: super::connection::MZ5_FILE_MAJOR_VERSION,
            minor_version: super::connection::MZ5_FILE_MINOR_VERSION,
            did_filtering: 0,
            delta_mz: conn.config.translating as u16,
            translate_inten: conn.config.translating as u16,
        }];
        macro_rules! put {
            ($v:expr, $t:expr, $list:expr) => {
                conn.create_and_write($v, $t, $list.len(), $list.as_ptr() as *const c_void)?
            };
        }
        unsafe {
            put!(
                DataSet::ControlledVocabulary,
                t.cont_vocab.id(),
                w.cont_vocab
            );
            put!(DataSet::FileContent, t.param_list.id(), w.file_content);
            put!(DataSet::Contact, t.param_list.id(), w.contacts);
            put!(DataSet::Run, t.run.id(), w.runs);
            put!(DataSet::SourceFiles, t.source_file.id(), w.source_files);
            put!(DataSet::Samples, t.sample.id(), w.samples);
            put!(DataSet::Software, t.software.id(), w.software);
            put!(DataSet::ScanSetting, t.scan_setting.id(), w.scan_settings);
            put!(
                DataSet::InstrumentConfiguration,
                t.instrument_configuration.id(),
                w.instruments
            );
            put!(
                DataSet::DataProcessing,
                t.data_processing.id(),
                w.data_processing
            );
            put!(DataSet::CVReference, t.cv_ref.id(), w.cvrefs);
            put!(DataSet::ParamGroups, t.param_group.id(), w.param_groups);
            put!(DataSet::CVParam, t.cv_param.id(), w.cv_params);
            put!(DataSet::UserParam, t.user_param.id(), w.usr_params);
            put!(DataSet::RefParam, t.ref_.id(), w.ref_params);
            put!(DataSet::FileInformation, t.file_information.id(), fi);
        }
    }
    conn.close()
}
