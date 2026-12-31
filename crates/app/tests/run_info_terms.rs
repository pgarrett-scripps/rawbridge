//! The terms of [`rawbridge::RunInfo`] against the mzML `rawbridge convert` writes for the same file:
//! model, sample, ion source, analyzers, detectors and ion mobility. They differ only where
//! msconvert writes a value the file does not state, or a wrong one.
//!
//! Data: committed slices, and public files in `~/Data/public/rawbridge` (not committed; a missing
//! file skips its row).

#[path = "../../../tests/support/require_fixtures.rs"]
mod require_fixtures;

use rawbridge::CvTerm;
use regex::Regex;
use std::path::{Path, PathBuf};
use std::process::Command;

/// Accessions as text: model, sample id, configurations as `source / analyzers / detectors`, ion
/// mobility. A missing value is "-".
#[derive(Clone, Debug, PartialEq)]
struct Terms {
    model: String,
    sample: String,
    configurations: Vec<String>,
    ion_mobility: String,
}

fn or_dash(text: Option<String>) -> String {
    text.unwrap_or_else(|| "-".into())
}

fn joined(terms: Vec<String>) -> String {
    or_dash((!terms.is_empty()).then(|| terms.join(" ")))
}

fn library(path: &Path) -> Terms {
    let run = rawbridge::open(path).unwrap();
    let info = run.info().unwrap();
    let one = |t: &Option<CvTerm>| or_dash(t.as_ref().map(|t| t.accession.clone()));
    let all = |t: &[CvTerm]| joined(t.iter().map(|t| t.accession.clone()).collect());
    let configurations = info.instrument_configurations.iter().map(|c| {
        let (analyzers, detectors) = (all(&c.analyzers), all(&c.detectors));
        format!("{} / {analyzers} / {detectors}", one(&c.ion_source))
    });
    Terms {
        model: one(&info.instrument_model_term),
        sample: or_dash(info.sample_id.clone()),
        configurations: configurations.collect(),
        ion_mobility: one(&info.ion_mobility_type),
    }
}

/// An XML id with its escapes ("_x0031_" is "1") as the text it stands for.
fn unescaped(id: &str) -> String {
    let escape = Regex::new("_x([0-9a-fA-F]{4})_").unwrap();
    let char_of = |c: &regex::Captures| {
        let code = u32::from_str_radix(&c[1], 16).unwrap();
        char::from_u32(code).unwrap().to_string()
    };
    escape.replace_all(id, char_of).into_owned()
}

/// The same from the text of an mzML, read without rawbridge's parser.
fn written(mzml: &str) -> Terms {
    let all = |pattern: &str, text: &str| -> Vec<String> {
        let pattern = Regex::new(pattern).unwrap();
        let found = pattern.captures_iter(text);
        found.map(|c| c[1].to_string()).collect()
    };
    let first = |pattern: &str, text: &str| all(pattern, text).into_iter().next();
    let head = &mzml[..mzml.find("<run ").unwrap()];
    let list = head.find("<instrumentConfigurationList").unwrap();
    // of a source the ionization comes first, then the inlet
    let parts = |tag: &str, text: &str| {
        all(
            &format!(r#"(?s)<{tag} order="\d+">.*?accession="(MS:\d+)""#),
            text,
        )
    };
    let configurations = all(
        r"(?s)<instrumentConfiguration (.*?)</instrumentConfiguration>",
        &head[list..],
    );
    let configurations = configurations.iter().map(|c| {
        let of = |tag| joined(parts(tag, c));
        format!("{} / {} / {}", of("source"), of("analyzer"), of("detector"))
    });
    let model = first(
        r#"accession="(MS:\d+)" name="[^"]*" value=""/>"#,
        &head[head.find("CommonInstrumentParams").unwrap_or(list)..],
    );
    let mobility = r#"accession="(MS:(?:1002476|1002815|1001581))""#;
    Terms {
        model: or_dash(model),
        sample: or_dash(first(r#"<sample id="([^"]*)""#, head).map(|id| unescaped(&id))),
        configurations: configurations.filter(|c| c != "- / - / -").collect(),
        ion_mobility: or_dash(first(mobility, mzml)),
    }
}

fn convert(path: &Path) -> Terms {
    let tag = path.file_stem().unwrap().to_string_lossy().replace(' ', "");
    let out = std::env::temp_dir().join(format!("rb-run-terms-{}-{tag}", std::process::id()));
    let ran = Command::new(env!("CARGO_BIN_EXE_rawbridge"))
        .arg("convert")
        .arg(path)
        .args(["--filter", "index [0,9]", "-o"])
        .arg(&out)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&ran.stderr);
    assert!(ran.status.success(), "{}: {said}", path.display());
    let file = std::fs::read_dir(&out).unwrap().next().unwrap().unwrap();
    let terms = written(&std::fs::read_to_string(file.path()).unwrap());
    std::fs::remove_dir_all(&out).unwrap();
    terms
}

/// What the library has in place of the terms msconvert writes.
type Correction = fn(&mut Terms);

fn same(_: &mut Terms) {}

fn no_model(t: &mut Terms) {
    t.model = "-".into();
}

fn no_source(t: &mut Terms) {
    for c in &mut t.configurations {
        assert!(c.starts_with("MS:1000073 / "), "{c}");
        *c = c.replacen("MS:1000073", "-", 1);
    }
}

/// Agilent: the file states electrospray, msconvert writes `written`.
fn electrospray(t: &mut Terms, written: &str) {
    no_model(t);
    for c in &mut t.configurations {
        assert!(c.starts_with(&format!("{written} / ")), "{c}");
        *c = c.replacen(written, "MS:1000073", 1);
    }
}

fn check(path: &Path, model: &str, mobility: &str, correction: Correction) {
    let mut expected = convert(path);
    correction(&mut expected);
    let found = library(path);
    assert_eq!(found, expected, "{}", path.display());
    let stated = (found.model.as_str(), found.ion_mobility.as_str());
    assert_eq!(stated, (model, mobility), "{}", path.display());
}

const DRIFT_TIME: &str = "MS:1002476";
const INVERSE_K0: &str = "MS:1002815";
const FAIMS: &str = "MS:1001581";

#[test]
fn committed_files_have_the_terms_convert_writes() {
    let tests = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rawbridge/tests");
    let tdf = tests.join("bruker_fixtures/PXD070049_Ultra_ddaPASEF_frames_7521-7536.d");
    check(&tdf, "MS:1003123", INVERSE_K0, same);
    let waters = tests.join("waters_fixtures/PXD028735_SynaptXS_DDA.raw");
    check(&waters, "-", DRIFT_TIME, no_model);
}

/// The committed mzML names no model but a general term; its parts are the file's.
#[test]
fn an_mzml_gives_the_terms_it_holds() {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/mini-parity/inputs/FT-HCD-MSX.mzML");
    let mut expected = written(&std::fs::read_to_string(&path).unwrap());
    no_model(&mut expected);
    let found = library(&path);
    assert_eq!(found, expected);
    assert!(!found.configurations.is_empty());
}

#[test]
fn public_files_have_the_terms_convert_writes() {
    let quadrupole: Correction = |t| {
        no_model(t);
        no_source(t);
        // msconvert writes the Q-TOF for a single quadrupole
        assert_eq!(
            t.configurations,
            ["- / MS:1000081 MS:1000081 MS:1000084 / MS:1000114"]
        );
        t.configurations = vec!["- / MS:1000081 / -".into()];
    };
    let triple_quadrupole_scans: Correction = |t| {
        no_source(t);
        t.configurations = vec!["- / MS:1000081 MS:1000081 MS:1000081 / MS:1000108".into()];
    };
    let impact_hd: Correction = |t| {
        assert_eq!(t.model, "MS:1001547"); // maXis series
        t.model = "MS:1002667".into();
    };
    let mobilion: Correction = |t| {
        no_model(t);
        no_source(t);
    };
    let microelectrospray: Correction = |t| electrospray(t, "MS:1000397");
    let jet_stream: Correction = |t| electrospray(t, "MS:1000398");
    let nanoelectrospray: Correction = |t| {
        no_model(t);
        assert!(t.configurations[0].starts_with("MS:1000398 / "));
    };
    let files: [(&str, &str, &str, Correction); 16] = [
        (
            "thermo/MTBLS10098/174 ab0583_ftms neg 310317_Recal.raw",
            "MS:1000555",
            "-",
            same,
        ),
        (
            "thermo/PXD015669/QEHF1_09763_JB.raw",
            "MS:1002523",
            "-",
            same,
        ),
        (
            "thermo/PXD066683/240612_HA_64.raw",
            "MS:1003028",
            FAIMS,
            same,
        ),
        (
            "sciex/MTBLS851/fresh_Mar1_neg.wiff",
            "MS:1000932",
            "-",
            no_source,
        ),
        (
            "sciex/PXD001824/02222013_Ecoli_MP_standardCond_chymo_wash2.wiff",
            "MS:1000139",
            "-",
            no_source,
        ),
        ("agilent/PXD020215/MC2.d", "-", "-", microelectrospray),
        ("agilent/panorama-1965/plate3-a3.d", "-", "-", jet_stream),
        (
            "agilent/PXD001507/HemocyteCellIngelS4_6.d",
            "-",
            "-",
            nanoelectrospray,
        ),
        (
            "agilent/MSV000103159/S815172745.d.DeMP.d",
            "-",
            DRIFT_TIME,
            no_model,
        ),
        ("waters/PXD045304/raw/A_1043.raw", "-", "-", no_model),
        (
            "shimadzu/MTBLS14423/100-w1.lcd",
            "MS:1003002",
            "-",
            no_source,
        ),
        ("shimadzu/MTBLS1960/st.lcd", "-", "-", quadrupole),
        (
            "shimadzu/MSV000087242/FE86.lcd",
            "MS:1003002",
            "-",
            triple_quadrupole_scans,
        ),
        (
            "baf/MSV000081681/Wash_GA1_01_19453.d",
            "MS:1002667",
            "-",
            impact_hd,
        ),
        ("mobilion/ccs.mbi", "-", DRIFT_TIME, mobilion),
        (
            "uimf/9pep_mix_1uM_4bit_50_12Dec11_encoded.uimf",
            "-",
            DRIFT_TIME,
            no_model,
        ),
    ];
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    for (name, model, mobility, correction) in files {
        let path = home.join("Data/public/rawbridge").join(name);
        if path.exists() {
            check(&path, model, mobility, correction);
        } else {
            require_fixtures::skip(format!("missing {}", path.display()));
        }
    }
}
