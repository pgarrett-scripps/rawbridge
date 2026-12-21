// Ported from ProteoWizard pwiz/data/msdata/Serializer_mzML.cpp (write path), IO.cpp,
// pwiz/data/msdata/DefaultReaderList.cpp (getSoftwarePwiz) and
// pwiz_tools/commandline/msconvert.cpp (stripSoftwareVersion, stripSourceFileLocation)
// at ed8dc8a (Apache-2.0). See NOTICE.

//! mzML 1.1 writer (owner: S1-mzml-write). pwiz: `Serializer_mzML::write` + `IO::write`.
//!
//! - [`MzMLWriter`] implements [`rawbridge_msdata::io::Writer`] for [`Format::MzML`].
//! - [`write_mzml`] is the serializer: `<?xml ...?>`, the optional `<indexedmzML>` wrapper,
//!   `<mzML>` (see [`io`]), then `<indexList>` with the byte offset of every `<spectrum` and
//!   `<chromatogram`, `<indexListOffset>` and `<fileChecksum>` (SHA-1 of every byte up to and
//!   including the `<fileChecksum>` start tag).
//! - [`xml`] is pwiz's `minimxml::XMLWriter` (layout, escaping, `encode_xml_id`).
//! - [`get_software_pwiz`], [`strip_software_version`] and [`strip_source_file_location`]
//!   are the msconvert/reader helpers the driver applies to the `MSData` before writing.
//!
//! Whole-file gzip is the driver's job: offsets count the bytes given to `out`.

pub mod io;
pub mod xml;

use io::ListWriteOptions;
use rawbridge_msdata::io::{Error, Format, Progress, Result, WriteConfig, Writer};
use rawbridge_msdata::model::cv::MS_pwiz;
use rawbridge_msdata::model::{MSData, Software, SoftwarePtr};
use std::io::Write as _;
use std::sync::Arc;
use xml::{Attributes, EmptyElementTag, STYLE_INLINE_INNER, XmlWriter, XmlWriterConfig};

/// The ProteoWizard version this clone reproduces (`pwiz::msdata::Version::str()`).
pub use rawbridge_msdata::model::PWIZ_VERSION;

/// pwiz `Serializer_mzML::Config`.
#[derive(Clone, Debug)]
pub struct SerializerConfig {
    /// Binary array encoding. The byte order is forced to little-endian, as pwiz does.
    pub binary_encoder: rawbridge_msdata::numcodec::Config,
    /// Write `<indexedmzML>` with index, offsets and checksum.
    pub indexed: bool,
    /// pwiz `continueOnError`: skip spectra/chromatograms whose retrieval fails.
    pub continue_on_error: bool,
    /// Worker threads spectra are read ahead with (1: none); speed only.
    pub threads: usize,
}

impl Default for SerializerConfig {
    fn default() -> Self {
        SerializerConfig {
            binary_encoder: rawbridge_msdata::numcodec::Config::default(),
            indexed: true,
            continue_on_error: false,
            threads: 1,
        }
    }
}

impl From<&WriteConfig> for SerializerConfig {
    fn from(c: &WriteConfig) -> Self {
        SerializerConfig {
            binary_encoder: c.binary_encoder.clone(),
            indexed: c.indexed,
            continue_on_error: c.continue_on_error,
            threads: c.worker_threads,
        }
    }
}

/// The mzML writer. pwiz: `Serializer_mzML` as used by `MSDataFile::write`.
#[derive(Clone, Copy, Debug, Default)]
pub struct MzMLWriter;

impl Writer for MzMLWriter {
    fn format(&self) -> Format {
        Format::MzML
    }

    fn write(
        &self,
        msd: &MSData,
        out: &mut dyn std::io::Write,
        config: &WriteConfig,
        progress: &mut dyn Progress,
    ) -> Result<()> {
        if config.format != Format::MzML {
            return Err(Error::Unsupported(format!(
                "[MzMLWriter] cannot write format {}",
                config.format
            )));
        }
        let mut buffered = std::io::BufWriter::with_capacity(1 << 20, out);
        write_mzml(msd, &mut buffered, &config.into(), progress)?;
        std::io::Write::flush(&mut buffered)?;
        Ok(())
    }
}

/// `writeSpectrumIndex` / `writeChromatogramIndex`.
fn write_index(
    w: &mut XmlWriter,
    name: &'static str,
    list_size: usize,
    positions: &[i64],
    ident: impl Fn(usize) -> Result<(String, String)>,
    who: &str,
) -> Result<()> {
    let mut a = Attributes::new();
    a.add("name", name);
    w.start_element("index", &a, EmptyElementTag::NotEmpty)?;
    w.push_style(STYLE_INLINE_INNER);
    if list_size > 0 {
        if list_size != positions.len() {
            return Err(Error::Malformed(who.to_string()));
        }
        for (i, &pos) in positions.iter().enumerate() {
            if pos < 0 {
                continue;
            }
            let (id, spot_id) = ident(i)?;
            let mut a = Attributes::new();
            a.add("idRef", id);
            if !spot_id.is_empty() {
                a.add("spotID", spot_id);
            }
            w.start_element("offset", &a, EmptyElementTag::NotEmpty)?;
            w.characters(&pos.to_string(), true)?;
            w.end_element()?;
        }
    }
    w.pop_style();
    w.end_element()?;
    Ok(())
}

/// [`write_mzml_with_log`] with skip messages going to stderr, where pwiz prints them.
pub fn write_mzml(
    msd: &MSData,
    out: &mut dyn std::io::Write,
    config: &SerializerConfig,
    progress: &mut dyn Progress,
) -> Result<()> {
    write_mzml_with_log(msd, out, config, progress, &mut |m| {
        let _ = writeln!(std::io::stderr(), "{m}");
    })
}

/// pwiz `Serializer_mzML::Impl::write`. Writes `msd` as mzML to `out`, pulling spectra
/// lazily in index order. Cancelling through `progress` stops writing as pwiz does (the
/// output is then truncated and `Ok` is returned). `log` receives the "Skipping ..." lines
/// pwiz prints under `continueOnError`.
///
/// Index entries (`idRef`, `spotID`) come from the list's `spectrum_identity(i)`, not from
/// the written spectrum, as in pwiz. Readers must therefore give identities the spotID pwiz
/// gives them (for example none for Bruker TSF, whose spectra do carry one).
pub fn write_mzml_with_log(
    msd: &MSData,
    out: &mut dyn std::io::Write,
    config: &SerializerConfig,
    progress: &mut dyn Progress,
    log: &mut dyn FnMut(&str),
) -> Result<()> {
    let mut w = XmlWriter::new(
        out,
        XmlWriterConfig {
            sha1_observer: true,
            ..XmlWriterConfig::default()
        },
    );
    w.processing_instruction("xml", "version=\"1.0\" encoding=\"utf-8\"")?;

    if config.indexed {
        let mut a = Attributes::new();
        a.add("xmlns", "http://psi.hupo.org/ms/mzml");
        a.add("xmlns:xsi", "http://www.w3.org/2001/XMLSchema-instance");
        a.add(
            "xsi:schemaLocation",
            "http://psi.hupo.org/ms/mzml http://psidev.info/files/ms/mzML/xsd/mzML1.1.2_idx.xsd",
        );
        w.start_element("indexedmzML", &a, EmptyElementTag::NotEmpty)?;
    }

    let mut spectrum_positions = Vec::new();
    let mut chromatogram_positions = Vec::new();
    let mut bde = config.binary_encoder.clone();
    bde.byte_order = rawbridge_msdata::numcodec::ByteOrder::LittleEndian; // mzML always little endian
    bde.format = rawbridge_msdata::numcodec::Format::MzML;
    let mut opts = ListWriteOptions {
        progress,
        continue_on_error: config.continue_on_error,
        log,
        threads: config.threads,
    };
    io::write_msdata(
        &mut w,
        msd,
        &bde,
        Some(&mut spectrum_positions),
        Some(&mut chromatogram_positions),
        &mut opts,
    )?;

    // don't write indexes if writing was cancelled
    if !opts.progress.update(0, 0, "writing indexes") {
        return Ok(());
    }

    if config.indexed {
        let index_list_offset = w.position_next();
        let mut a = Attributes::new();
        a.add("count", "2");
        w.start_element("indexList", &a, EmptyElementTag::NotEmpty)?;
        let sl = msd.run.spectrum_list_ptr.as_ref();
        write_index(
            &mut w,
            "spectrum",
            sl.map_or(0, |l| l.size()),
            &spectrum_positions,
            |i| {
                let s = sl.expect("size > 0").spectrum_identity(i)?;
                Ok((s.id.clone(), s.spot_id.clone()))
            },
            "[Serializer_mzML::writeSpectrumIndex()] Sizes differ.",
        )?;
        let cl = msd.run.chromatogram_list_ptr.as_ref();
        write_index(
            &mut w,
            "chromatogram",
            cl.map_or(0, |l| l.size()),
            &chromatogram_positions,
            |i| {
                let c = cl.expect("size > 0").chromatogram_identity(i)?;
                Ok((c.id.clone(), String::new()))
            },
            "[Serializer_mzML::WriteChromatogramIndex()] sizes differ.",
        )?;
        w.end_element()?; // indexList
        w.push_style(STYLE_INLINE_INNER);
        w.start("indexListOffset")?;
        w.characters(&index_list_offset.to_string(), true)?;
        w.end_element()?;
        w.start("fileChecksum")?;
        let hash = w.sha1_hex().expect("sha1 observer enabled");
        w.characters(&hash, true)?;
        w.end_element()?;
        w.pop_style();
        w.end_element()?; // indexedmzML
    }
    w.flush()?;
    Ok(())
}

/// pwiz `getSoftwarePwiz` (DefaultReaderList.cpp): the software entry with MS:1000615
/// "ProteoWizard software" and `version`, appended as `pwiz_<version>` if absent.
/// Readers call this with [`PWIZ_VERSION`].
pub fn get_software_pwiz(software_ptrs: &mut Vec<SoftwarePtr>, version: &str) -> SoftwarePtr {
    if let Some(s) = software_ptrs
        .iter()
        .find(|s| s.has_cv_param(MS_pwiz) && s.version == version)
    {
        return s.clone();
    }
    let mut s = Software::new(format!("pwiz_{version}"));
    s.set_cv(MS_pwiz);
    s.version = version.to_string();
    let sp = Arc::new(s);
    software_ptrs.push(sp.clone());
    sp
}

/// msconvert `--stripVersionFromSoftware`: every software in `msd.softwarePtrs` gets an
/// empty version. Applied by the driver right before writing.
pub fn strip_software_version(msd: &mut MSData) {
    for s in &mut msd.software_ptrs {
        Arc::make_mut(s).version.clear();
    }
}

/// msconvert `--stripLocationFromSourceFiles`: every sourceFile location becomes
/// `file:///`. Applied by the driver right before writing.
pub fn strip_source_file_location(msd: &mut MSData) {
    for sf in &mut msd.file_description.source_file_ptrs {
        Arc::make_mut(sf).location = "file:///".to_string();
    }
}
