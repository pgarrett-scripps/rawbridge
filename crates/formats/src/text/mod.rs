// Ported from ProteoWizard pwiz/data/msdata/TextWriter.hpp and the Format_Text branch of
// pwiz/data/msdata/MSDataFile.cpp (writeStream) at ed8dc8a (Apache-2.0). See NOTICE.

//! msconvert `--text` output.
//!
//! pwiz writes `Format_Text` with `TextWriter(os, 0, -1)(msd)`: an indented dump of the
//! whole `MSData`, every spectrum and chromatogram with all binary data values. This crate
//! is a literal port of `TextWriter` that streams to a [`std::io::Write`].
//!
//! | pwiz | here |
//! | --- | --- |
//! | `TextWriter(os, depth, arrayExampleCount)` | [`TextWriter::new`] |
//! | `TextWriter::child()` | [`TextWriter::child`] |
//! | `operator()(...)` overloads | one method per type ([`TextWriter::msdata`], [`TextWriter::spectrum`], ...) |
//! | `MSDataFile::write` with `Format_Text` | [`TextSerializer`] ([`rawbridge_msdata::io::Writer`]) |
//!
//! Every line ends in `\n` (pwiz opens output files in binary mode). Binary data values are
//! printed as `ostream << double` with `precision(12)`, i.e. C `%.12g` as the MSVC UCRT
//! renders it; integer arrays as plain decimal.

use rawbridge_cv::{CVID_Unknown, cv_term_info};
use rawbridge_msdata::io::{Format, Progress, WriteConfig, Writer};
use rawbridge_msdata::model::*;
use std::io::{self, Write};

/// The output sink shared by a `TextWriter` and its children. Remembers the first I/O
/// error so that the pwiz-style chained calls stay infallible; [`TextWriter::finish`]
/// (or [`write_msdata`]) reports it.
pub struct Sink<'a> {
    out: &'a mut dyn Write,
    error: Option<io::Error>,
}

impl<'a> Sink<'a> {
    /// Wraps an output stream.
    pub fn new(out: &'a mut dyn Write) -> Self {
        Sink { out, error: None }
    }

    fn write_all(&mut self, bytes: &[u8]) {
        if self.error.is_none()
            && let Err(e) = self.out.write_all(bytes)
        {
            self.error = Some(e);
        }
    }

    /// The first I/O error seen, if any.
    pub fn take_error(&mut self) -> Option<io::Error> {
        self.error.take()
    }
}

/// pwiz `TextWriter`: writes MSData objects as indented text, two spaces per depth level.
pub struct TextWriter<'s, 'a> {
    sink: &'s mut Sink<'a>,
    depth: usize,
    array_example_count: usize,
}

impl<'s, 'a> TextWriter<'s, 'a> {
    /// pwiz `TextWriter(os, depth, arrayExampleCount)`. A negative `array_example_count`
    /// means unlimited (pwiz maps it to `numeric_limits<size_t>::max()`); pwiz's default
    /// is 3, msconvert's `Format_Text` uses -1.
    pub fn new(sink: &'s mut Sink<'a>, depth: usize, array_example_count: i64) -> Self {
        TextWriter {
            sink,
            depth,
            array_example_count: usize::try_from(array_example_count).unwrap_or(usize::MAX),
        }
    }

    /// pwiz `child()`: a writer one level deeper on the same stream.
    pub fn child(&mut self) -> TextWriter<'_, 'a> {
        TextWriter {
            sink: self.sink,
            depth: self.depth + 1,
            array_example_count: self.array_example_count,
        }
    }

    /// The first I/O error seen on the stream, if any.
    pub fn finish(self) -> io::Result<()> {
        match self.sink.take_error() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// pwiz `operator()(const std::string&)`: `indent_ << text << std::endl`.
    pub fn line(&mut self, text: &str) -> &mut Self {
        let mut s = String::with_capacity(self.depth * 2 + text.len() + 1);
        for _ in 0..self.depth {
            s.push_str("  ");
        }
        s.push_str(text);
        s.push('\n');
        self.sink.write_all(s.as_bytes());
        self
    }

    /// pwiz `operator()(const CVParam&)`.
    pub fn cv_param(&mut self, p: &CVParam) -> &mut Self {
        let mut s = String::from("cvParam: ");
        s.push_str(cv_term_info(p.cvid).name);
        if !p.value.is_empty() {
            s.push_str(", ");
            s.push_str(&p.value);
        }
        if p.units != CVID_Unknown {
            s.push_str(", ");
            s.push_str(p.units_name());
        }
        self.line(&s)
    }

    /// pwiz `operator()(const UserParam&)`.
    pub fn user_param(&mut self, p: &UserParam) -> &mut Self {
        let mut s = String::from("userParam: ");
        s.push_str(&p.name);
        if !p.value.is_empty() {
            s.push_str(", ");
            s.push_str(&p.value);
        }
        if !p.type_.is_empty() {
            s.push_str(", ");
            s.push_str(&p.type_);
        }
        if p.units != CVID_Unknown {
            s.push_str(", ");
            s.push_str(cv_term_info(p.units).name);
        }
        self.line(&s)
    }

    /// pwiz `operator()(const ParamContainer&)`: group refs, then cvParams, then userParams,
    /// all at this writer's depth.
    pub fn params(&mut self, pc: &ParamContainer) -> &mut Self {
        for g in &pc.param_group_ptrs {
            self.line(&format!("referenceableParamGroupRef: {}", g.id));
        }
        for p in &pc.cv_params {
            self.cv_param(p);
        }
        for p in &pc.user_params {
            self.user_param(p);
        }
        self
    }

    /// pwiz `operator()(label, vector)`: the label, then each element through `child()`.
    fn list<T>(
        &mut self,
        label: &str,
        items: &[T],
        mut each: impl FnMut(&mut TextWriter<'_, 'a>, &T),
    ) {
        self.line(label);
        for item in items {
            each(&mut self.child(), item);
        }
    }

    /// pwiz `operator()(const MSData&, bool metadata_only)`.
    pub fn msdata(&mut self, msd: &MSData, metadata_only: bool) -> Result<&mut Self> {
        self.line("msdata:");
        self.child().line(&format!("id: {}", msd.id));
        if !msd.accession.is_empty() {
            self.child().line(&format!("accession: {}", msd.accession));
        }
        if !msd.version().is_empty() {
            self.child().line(&format!("version: {}", msd.version()));
        }
        if !msd.cvs.is_empty() {
            self.child().list("cvList: ", &msd.cvs, |w, cv| {
                w.cv(cv);
            });
        }
        if !msd.file_description.empty() {
            self.child().file_description(&msd.file_description);
        }
        if !msd.param_group_ptrs.is_empty() {
            self.child()
                .list("paramGroupList: ", &msd.param_group_ptrs, |w, pg| {
                    w.param_group(pg);
                });
        }
        if !msd.sample_ptrs.is_empty() {
            self.child().list("sampleList: ", &msd.sample_ptrs, |w, s| {
                w.sample(s);
            });
        }
        if !msd.software_ptrs.is_empty() {
            self.child()
                .list("softwareList: ", &msd.software_ptrs, |w, s| {
                    w.software(s);
                });
        }
        if !msd.scan_settings_ptrs.is_empty() {
            self.child()
                .list("scanSettingsList: ", &msd.scan_settings_ptrs, |w, s| {
                    w.scan_settings(s);
                });
        }
        if !msd.instrument_configuration_ptrs.is_empty() {
            self.child().list(
                "instrumentConfigurationList: ",
                &msd.instrument_configuration_ptrs,
                |w, ic| {
                    w.instrument_configuration(ic);
                },
            );
        }
        if !msd.data_processing_ptrs.is_empty() {
            self.child().list(
                "dataProcessingList: ",
                &msd.data_processing_ptrs,
                |w, dp| {
                    w.data_processing(dp);
                },
            );
        }
        if !msd.run.empty() {
            self.child().run(&msd.run, metadata_only)?;
        }
        Ok(self)
    }

    /// pwiz `operator()(const CV&)`.
    pub fn cv(&mut self, cv: &CV) -> &mut Self {
        self.line("cv:");
        self.child()
            .line(&format!("id: {}", cv.id))
            .line(&format!("fullName: {}", cv.full_name))
            .line(&format!("version: {}", cv.version))
            .line(&format!("URI: {}", cv.uri));
        self
    }

    /// pwiz `operator()(const FileDescription&)`. The sourceFileList label is written even
    /// when the list is empty.
    pub fn file_description(&mut self, fd: &FileDescription) -> &mut Self {
        self.line("fileDescription:");
        {
            let mut c = self.child();
            c.line("fileContent:");
            c.child().params(&fd.file_content.params);
        }
        self.child()
            .list("sourceFileList: ", &fd.source_file_ptrs, |w, sf| {
                w.source_file(sf);
            });
        for contact in &fd.contacts {
            let mut c = self.child();
            c.line("contact:");
            c.child().params(&contact.params);
        }
        self
    }

    /// pwiz `operator()(const SourceFile&)`.
    pub fn source_file(&mut self, sf: &SourceFile) -> &mut Self {
        self.line("sourceFile:");
        self.child()
            .line(&format!("id: {}", sf.id))
            .line(&format!("name: {}", sf.name))
            .line(&format!("location: {}", sf.location))
            .params(&sf.params);
        self
    }

    /// pwiz `operator()(const ParamGroup&)`.
    pub fn param_group(&mut self, pg: &ParamGroup) -> &mut Self {
        self.line("paramGroup:");
        self.child()
            .line(&format!("id: {}", pg.id))
            .params(&pg.params);
        self
    }

    /// pwiz `operator()(const Sample&)`.
    pub fn sample(&mut self, s: &Sample) -> &mut Self {
        self.line("sample:");
        self.child()
            .line(&format!("id: {}", s.id))
            .line(&format!("name: {}", s.name))
            .params(&s.params);
        self
    }

    /// pwiz `operator()(const InstrumentConfiguration&)`.
    pub fn instrument_configuration(&mut self, ic: &InstrumentConfiguration) -> &mut Self {
        self.line("instrumentConfiguration:");
        self.child()
            .line(&format!("id: {}", ic.id))
            .params(&ic.params);
        if !ic.component_list.is_empty() {
            let mut c = self.child();
            c.line("componentList:");
            for component in ic.component_list.iter() {
                c.child().component(component);
            }
        }
        if let Some(s) = &ic.software_ptr
            && !s.empty()
        {
            self.child().line(&format!("softwareRef: {}", s.id));
        }
        self
    }

    /// pwiz `operator()(const Component&)`. A component of unknown type gets no header line,
    /// but its order and params are still written one level deeper.
    pub fn component(&mut self, c: &Component) -> &mut Self {
        match c.type_ {
            ComponentType::Source => {
                self.line("source: ");
            }
            ComponentType::Analyzer => {
                self.line("analyzer: ");
            }
            ComponentType::Detector => {
                self.line("detector: ");
            }
            ComponentType::Unknown => {}
        }
        self.child()
            .line(&format!("order: {}", c.order))
            .params(&c.params);
        self
    }

    /// pwiz `operator()(const Software&)`.
    pub fn software(&mut self, s: &Software) -> &mut Self {
        self.line("software:");
        self.child()
            .line(&format!("id: {}", s.id))
            .line(&format!("version: {}", s.version))
            .params(&s.params);
        self
    }

    /// pwiz `operator()(const ProcessingMethod&)`.
    pub fn processing_method(&mut self, pm: &ProcessingMethod) -> &mut Self {
        self.line("processingMethod:");
        self.child().line(&format!("order: {}", pm.order));
        if let Some(s) = &pm.software_ptr
            && !s.empty()
        {
            self.child().line(&format!("softwareRef: {}", s.id));
        }
        self.child().params(&pm.params);
        self
    }

    /// pwiz `operator()(const DataProcessing&)`.
    pub fn data_processing(&mut self, dp: &DataProcessing) -> &mut Self {
        self.line("dataProcessing:");
        self.child().line(&format!("id: {}", dp.id));
        for pm in &dp.processing_methods {
            self.child().processing_method(pm);
        }
        self
    }

    /// pwiz `operator()(const Target&)`.
    pub fn target(&mut self, t: &Target) -> &mut Self {
        self.line("target:");
        self.child().params(&t.params);
        self
    }

    /// pwiz `operator()(const ScanSettings&)`. The sourceFileList label is always written.
    pub fn scan_settings(&mut self, s: &ScanSettings) -> &mut Self {
        self.line("scanSettings:");
        self.child().line(&format!("id: {}", s.id));
        for t in &s.targets {
            self.child().target(t);
        }
        self.child()
            .list("sourceFileList: ", &s.source_file_ptrs, |w, sf| {
                w.source_file(sf);
            });
        self
    }

    /// pwiz `operator()(const Run&, bool metadata_only)`.
    pub fn run(&mut self, run: &Run, metadata_only: bool) -> Result<&mut Self> {
        self.line("run:");
        self.child().line(&format!("id: {}", run.id));
        if let Some(ic) = &run.default_instrument_configuration_ptr {
            self.child()
                .line(&format!("defaultInstrumentConfigurationRef: {}", ic.id));
        }
        if let Some(s) = &run.sample_ptr {
            self.child().line(&format!("sampleRef: {}", s.id));
        }
        if !run.start_time_stamp.is_empty() {
            self.child()
                .line(&format!("startTimeStamp: {}", run.start_time_stamp));
        }
        self.child().params(&run.params);
        if let Some(sf) = &run.default_source_file_ptr {
            self.child()
                .line(&format!("defaultSourceFileRef: {}", sf.id));
        }
        if let Some(sl) = &run.spectrum_list_ptr {
            self.child().spectrum_list(sl.as_ref(), metadata_only)?;
        }
        if let Some(cl) = &run.chromatogram_list_ptr {
            self.child().chromatogram_list(cl.as_ref(), metadata_only)?;
        }
        Ok(self)
    }

    /// pwiz `operator()(const SpectrumList&, bool metadata_only)`. Spectra are fetched with
    /// binary data, in index order. Stops early once the stream has failed.
    pub fn spectrum_list(
        &mut self,
        sl: &dyn SpectrumList,
        metadata_only: bool,
    ) -> Result<&mut Self> {
        let mut text = format!("spectrumList ({} spectra)", sl.size());
        if !metadata_only {
            text.push(':');
        }
        self.line(&text);
        if let Some(dp) = sl.data_processing_ptr() {
            self.child().data_processing(&dp);
        }
        if !metadata_only {
            for index in 0..sl.size() {
                if self.sink.error.is_some() {
                    break;
                }
                self.child().spectrum(&*sl.spectrum(index, true)?);
                sl.written(index);
            }
        }
        Ok(self)
    }

    /// pwiz `operator()(const ChromatogramList&, bool metadata_only)`.
    pub fn chromatogram_list(
        &mut self,
        cl: &dyn ChromatogramList,
        metadata_only: bool,
    ) -> Result<&mut Self> {
        let mut text = format!("chromatogramList ({} chromatograms)", cl.size());
        if !metadata_only {
            text.push(':');
        }
        self.line(&text);
        if let Some(dp) = cl.data_processing_ptr() {
            self.child().data_processing(&dp);
        }
        if !metadata_only {
            for index in 0..cl.size() {
                if self.sink.error.is_some() {
                    break;
                }
                self.child().chromatogram(&*cl.chromatogram(index, true)?);
            }
        }
        Ok(self)
    }

    /// pwiz `operator()(const Spectrum&)`.
    pub fn spectrum(&mut self, s: &Spectrum) -> &mut Self {
        self.line("spectrum:");
        self.child()
            .line(&format!("index: {}", s.identity.index))
            .line(&format!("id: {}", s.identity.id));
        if !s.identity.spot_id.is_empty() {
            self.child()
                .line(&format!("spotID: {}", s.identity.spot_id));
        }
        if let Some(sf) = &s.source_file_ptr {
            self.child().source_file(sf);
        }
        {
            let mut c = self.child();
            c.line(&format!("defaultArrayLength: {}", s.default_array_length));
            if let Some(dp) = &s.data_processing_ptr {
                c.data_processing(dp);
            }
            c.params(&s.params);
        }
        if !s.scan_list.empty() {
            self.child().scan_list(&s.scan_list);
        }
        if !s.precursors.is_empty() {
            self.child().list("precursorList: ", &s.precursors, |w, p| {
                w.precursor(p);
            });
        }
        for a in &s.binary_data_array_ptrs {
            self.child().binary_data_array(a);
        }
        for a in &s.integer_data_array_ptrs {
            self.child().integer_data_array(a);
        }
        self
    }

    /// pwiz `operator()(const Chromatogram&)`.
    pub fn chromatogram(&mut self, c: &Chromatogram) -> &mut Self {
        self.line("chromatogram:");
        {
            let mut w = self.child();
            w.line(&format!("index: {}", c.identity.index))
                .line(&format!("id: {}", c.identity.id))
                .line(&format!("defaultArrayLength: {}", c.default_array_length));
            if let Some(dp) = &c.data_processing_ptr {
                w.data_processing(dp);
            }
            w.params(&c.params);
        }
        if !c.precursor.empty() {
            self.child().precursor(&c.precursor);
        }
        if !c.product.empty() {
            self.child().product(&c.product);
        }
        for a in &c.binary_data_array_ptrs {
            self.child().binary_data_array(a);
        }
        for a in &c.integer_data_array_ptrs {
            self.child().integer_data_array(a);
        }
        self
    }

    /// pwiz `operator()(const ScanList&)`: its params and the "scanList:" label at this
    /// writer's own depth (not a child), then each scan one level deeper.
    pub fn scan_list(&mut self, sl: &ScanList) -> &mut Self {
        self.params(&sl.params);
        self.list("scanList:", &sl.scans, |w, scan| {
            w.scan(scan);
        });
        self
    }

    /// pwiz `operator()(const Scan&)`. A referenced instrumentConfiguration is written out
    /// in full, not as a reference.
    pub fn scan(&mut self, scan: &Scan) -> &mut Self {
        self.line("scan:");
        if !scan.spectrum_id.is_empty() {
            self.child()
                .line(&format!("spectrumID: {}", scan.spectrum_id));
        }
        if !scan.external_spectrum_id.is_empty() {
            self.child().line(&format!(
                "externalSpectrumID: {}",
                scan.external_spectrum_id
            ));
        }
        if let Some(sf) = &scan.source_file_ptr {
            self.child().source_file(sf);
        }
        if let Some(ic) = &scan.instrument_configuration_ptr {
            self.child().instrument_configuration(ic);
        }
        self.child().params(&scan.params);
        if !scan.scan_windows.is_empty() {
            self.child()
                .list("scanWindowList: ", &scan.scan_windows, |w, window| {
                    w.scan_window(window);
                });
        }
        self
    }

    /// pwiz `operator()(const ScanWindow&)`: cvParams only (no group refs or userParams).
    pub fn scan_window(&mut self, window: &ScanWindow) -> &mut Self {
        self.line("scanWindow:");
        for p in &window.params.cv_params {
            self.child().cv_param(p);
        }
        self
    }

    /// pwiz `operator()(const BinaryDataArrayPtr&)` (`writeBinaryDataArray`).
    pub fn binary_data_array(&mut self, a: &BinaryDataArray) -> &mut Self {
        if a.empty() {
            return self;
        }
        self.data_array(
            &a.params,
            &a.data,
            |v| format_double_12(*v),
            a.data_processing_ptr.as_deref(),
        )
    }

    /// pwiz `operator()(const IntegerDataArrayPtr&)` (`writeBinaryDataArray`).
    pub fn integer_data_array(&mut self, a: &IntegerDataArray) -> &mut Self {
        if a.empty() {
            return self;
        }
        self.data_array(
            &a.params,
            &a.data,
            |v| v.to_string(),
            a.data_processing_ptr.as_deref(),
        )
    }

    /// Body of pwiz `writeBinaryDataArray` for a non-empty array.
    fn data_array<V>(
        &mut self,
        params: &ParamContainer,
        data: &[V],
        fmt: impl Fn(&V) -> String,
        dp: Option<&DataProcessing>,
    ) -> &mut Self {
        self.line("binaryDataArray:");
        self.child().params(params);
        if let Some(d) = dp
            && !d.empty()
        {
            self.child().data_processing(d);
        }
        if !data.is_empty() {
            let mut s = format!("binary: [{}] ", data.len());
            for v in data.iter().take(self.array_example_count) {
                s.push_str(&fmt(v));
                s.push(' ');
            }
            if data.len() > self.array_example_count {
                s.push_str("...");
            }
            self.child().line(&s);
        }
        self
    }

    /// pwiz `operator()(const Precursor&)`. spectrumRef is written even when empty.
    pub fn precursor(&mut self, p: &Precursor) -> &mut Self {
        self.line("precursor:");
        self.child()
            .line(&format!("spectrumRef: {}", p.spectrum_id))
            .params(&p.params);
        if !p.isolation_window.empty() {
            self.child().line("isolationWindow:");
            self.child().child().params(&p.isolation_window.params);
        }
        if !p.selected_ions.is_empty() {
            self.child()
                .list("selectedIons:", &p.selected_ions, |w, si| {
                    w.selected_ion(si);
                });
        }
        if !p.activation.empty() {
            self.child().line("activation:");
            self.child().child().params(&p.activation.params);
        }
        self
    }

    /// pwiz `operator()(const SelectedIon&)`.
    pub fn selected_ion(&mut self, si: &SelectedIon) -> &mut Self {
        self.line("selectedIon:");
        self.child().params(&si.params);
        self
    }

    /// pwiz `operator()(const Product&)`.
    pub fn product(&mut self, p: &Product) -> &mut Self {
        self.line("product:");
        if !p.isolation_window.empty() {
            self.child().line("isolationWindow:");
            self.child().child().params(&p.isolation_window.params);
        }
        self
    }
}

/// `std::ostream << double` with `precision(12)` and default float field (C `%.12g`), as
/// the MSVC runtime of the msconvert 3.0.26121 Windows build prints it.
///
/// Measured against oracle `--text` output: the exact binary value is rounded to 12
/// significant digits with ties away from zero (`26488.14453125` prints `26488.1445313`;
/// glibc and Rust round that tie to even, `26488.1445312`). NaN uses the UCRT spellings
/// (`nan`, `-nan(ind)` for the default indeterminate NaN, `nan(snan)` for a signalling
/// NaN); infinities are `inf` and `-inf`.
pub fn format_double_12(v: f64) -> String {
    rawbridge_msdata::model::lexical::format_g_msvc(v, 12)
}

/// pwiz `MSDataFile::write` for `Format_Text`: `TextWriter(os, 0, -1)(msd)`.
pub fn write_msdata(msd: &MSData, out: &mut dyn Write) -> rawbridge_msdata::io::Result<()> {
    let mut buffered = io::BufWriter::with_capacity(1 << 16, out);
    let mut sink = Sink::new(&mut buffered);
    let mut w = TextWriter::new(&mut sink, 0, -1);
    w.msdata(msd, false)?;
    w.finish()?;
    buffered.flush()?;
    Ok(())
}

/// The `--text` writer. pwiz passes no iteration listener to `TextWriter`, so no progress
/// is reported; the binary encoder settings (precision, compression) do not apply to text.
#[derive(Clone, Copy, Debug, Default)]
pub struct TextSerializer;

impl Writer for TextSerializer {
    fn format(&self) -> Format {
        Format::Text
    }

    fn write(
        &self,
        msd: &MSData,
        out: &mut dyn Write,
        config: &WriteConfig,
        _progress: &mut dyn Progress,
    ) -> rawbridge_msdata::io::Result<()> {
        if config.format != Format::Text {
            return Err(rawbridge_msdata::io::Error::Unsupported(format!(
                "[TextSerializer] cannot write format {}",
                config.format
            )));
        }
        write_msdata(msd, out)
    }
}

#[cfg(test)]
mod tests;
