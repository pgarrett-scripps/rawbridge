// Ported from ProteoWizard pwiz_tools/commandline/msconvert.cpp (addContactInfo,
// stripSourceFileLocation, stripSoftwareVersion), pwiz/data/msdata/MSDataFile.cpp
// (calculateSourceFileSHA1, calculateSHA1Checksums), pwiz/data/msdata/IO.cpp (read Contact) and
// pwiz/utility/misc/SHA1Calculator.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! The edits msconvert itself makes to an `MSData` before writing it.

use rawbridge_msdata::io::{Error, Result};
use rawbridge_msdata::model::{CVID, Contact, MS_SHA_1, MSData, ParamGroup, UserParam};
use std::collections::HashMap;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

/// `addContactInfo(msd, contactFilename)` (msconvert.cpp:828-840). A file that cannot be opened
/// is reported through `warn` (pwiz: `cerr << "unable to read contact info: " << name`) and
/// skipped; a file that does not parse is an error (pwiz's SAX handler throws).
pub fn add_contact_info(
    msd: &mut MSData,
    contact_filename: &str,
    warn: &mut dyn FnMut(&str),
) -> Result<()> {
    let text = match std::fs::read(contact_filename) {
        Ok(bytes) => bytes,
        Err(_) => {
            warn(&format!(
                "unable to read contact info: {contact_filename}\n"
            ));
            return Ok(());
        }
    };
    let text = String::from_utf8(text)
        .map_err(|_| Error::Malformed(format!("[IO::read] {contact_filename} is not UTF-8")))?;
    let contact = read_contact(&text)?;
    msd.file_description.contacts.push(contact);
    Ok(())
}

/// `IO::read(istream, Contact)`: a `HandlerNamedParamContainer("contact")`. The `contact`
/// element itself is accepted anywhere; `cvParam`, `userParam` and
/// `referenceableParamGroupRef` children fill the container; any other element is
/// `[IO::HandlerParamContainer] Unknown element <name>`.
pub fn read_contact(xml: &str) -> Result<Contact> {
    use quick_xml::XmlVersion;
    use quick_xml::events::{BytesStart, Event};

    fn attr(e: &BytesStart<'_>, key: &str) -> Result<Option<String>> {
        for a in e.attributes() {
            let a = a.map_err(|err| Error::Malformed(format!("[SAXParser] {err}")))?;
            if a.key.as_ref() == key.as_bytes() {
                let v = a
                    .normalized_value(XmlVersion::Implicit1_0)
                    .map_err(|err| Error::Malformed(format!("[SAXParser] {err}")))?;
                return Ok(Some(v.into_owned()));
            }
        }
        Ok(None)
    }
    fn term(accession: &str) -> Result<CVID> {
        rawbridge_cv::cv_term_info_by_id(accession)
            .map(|t| t.cvid)
            .map_err(|e| Error::Malformed(e.0))
    }

    let mut contact = Contact::default();
    let mut reader = quick_xml::Reader::from_str(xml);
    loop {
        let event = reader
            .read_event()
            .map_err(|err| Error::Malformed(format!("[SAXParser] {err}")))?;
        let e = match event {
            Event::Start(e) | Event::Empty(e) => e,
            Event::Eof => break,
            _ => continue,
        };
        let name = String::from_utf8_lossy(e.name().as_ref()).into_owned();
        match name.as_str() {
            "contact" => {}
            "cvParam" => {
                let mut p =
                    rawbridge_msdata::model::CVParam::new(rawbridge_msdata::model::CVID_Unknown);
                if let Some(acc) = attr(&e, "accession")? {
                    p.cvid = term(&acc)?;
                }
                p.value = attr(&e, "value")?.unwrap_or_default();
                if let Some(u) = attr(&e, "unitAccession")? {
                    p.units = term(&u)?;
                }
                contact.params.cv_params.push(p);
            }
            "userParam" => {
                let mut p = UserParam::named("");
                p.name = attr(&e, "name")?.unwrap_or_default();
                p.value = attr(&e, "value")?.unwrap_or_default();
                p.type_ = attr(&e, "type")?.unwrap_or_default();
                if let Some(u) = attr(&e, "unitAccession")?
                    && !u.is_empty()
                {
                    p.units = term(&u)?;
                }
                contact.params.user_params.push(p);
            }
            "referenceableParamGroupRef" => {
                // pwiz leaves a placeholder that nothing resolves later
                if let Some(id) = attr(&e, "ref")?
                    && !id.is_empty()
                {
                    contact
                        .params
                        .param_group_ptrs
                        .push(Arc::new(ParamGroup::new(id)));
                }
            }
            other => {
                return Err(Error::Malformed(format!(
                    "[IO::HandlerParamContainer] Unknown element {other}"
                )));
            }
        }
    }
    Ok(contact)
}

/// `stripSourceFileLocation` (msconvert.cpp:843-847).
pub fn strip_source_file_location(msd: &mut MSData) {
    for sf in &mut msd.file_description.source_file_ptrs {
        Arc::make_mut(sf).location = "file:///".to_string();
    }
}

/// `stripSoftwareVersion` (msconvert.cpp:850-854).
pub fn strip_software_version(msd: &mut MSData) {
    for sw in &mut msd.software_ptrs {
        Arc::make_mut(sw).version = String::new();
    }
}

/// The path pwiz hashes for a source file: `location` without `file://` (case-insensitive) and
/// trimmed of `/` on both ends, joined with `name`. `None` when the location is not a file URI.
///
/// pwiz trims the leading `/` because Windows locations look like `file:///C:/dir`. On POSIX
/// that would make `/home/x` relative, so the clone restores the root for locations that are
/// not drive-letter paths (documented in DIFFERENCES.md).
pub fn source_file_path(location: &str, name: &str) -> Option<PathBuf> {
    const PREFIX: &str = "file://";
    if !location
        .get(..PREFIX.len())
        .is_some_and(|p| p.eq_ignore_ascii_case(PREFIX))
    {
        return None;
    }
    let trimmed = location[PREFIX.len()..].trim_matches('/');
    let is_drive = trimmed.as_bytes().get(1) == Some(&b':');
    let mut p = if cfg!(windows) || is_drive {
        PathBuf::from(trimmed)
    } else {
        PathBuf::from(format!("/{trimmed}"))
    };
    if !name.is_empty() {
        p.push(name);
    }
    Some(p)
}

fn sha1_cache() -> &'static Mutex<HashMap<PathBuf, String>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `SHA1Calculator::hashFile`: lowercase hex.
pub fn sha1_file(path: &Path) -> Result<String> {
    use sha1::{Digest, Sha1};
    let fail = || {
        Error::Malformed(format!(
            "[SHA1Calculator] Error hashing file {}",
            path.display()
        ))
    };
    let mut file = std::fs::File::open(path).map_err(|_| fail())?;
    let mut hasher = Sha1::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf).map_err(|_| fail())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// `calculateSourceFileSHA1` for one source file: skipped if it already has MS:1000569, if its
/// location is not a `file://` URI, or if the file is missing or a directory. Hashes are cached
/// per path for the life of the process, as pwiz does.
fn source_file_sha1(location: &str, name: &str) -> Result<Option<String>> {
    let Some(p) = source_file_path(location, name) else {
        return Ok(None);
    };
    if let Some(h) = sha1_cache().lock().expect("sha1 cache").get(&p) {
        return Ok(Some(h.clone()));
    }
    match std::fs::metadata(&p) {
        Ok(m) if !m.is_dir() => {}
        _ => return Ok(None),
    }
    let h = sha1_file(&p)?;
    sha1_cache()
        .lock()
        .expect("sha1 cache")
        .insert(p, h.clone());
    Ok(Some(h))
}

/// `calculateSHA1Checksums(msd)` (MSDataFile.cpp).
pub fn calculate_sha1_checksums(msd: &mut MSData) -> Result<()> {
    for sf in &mut msd.file_description.source_file_ptrs {
        if sf.has_cv_param(MS_SHA_1) {
            continue;
        }
        if let Some(h) = source_file_sha1(&sf.location, &sf.name)? {
            Arc::make_mut(sf).set_value(MS_SHA_1, h);
        }
    }
    Ok(())
}
