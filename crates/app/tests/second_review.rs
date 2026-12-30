//! What `rawbridge convert` must not do without a word: replace a file it reads or has just
//! written, write a file without spectra, or read damaged data.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const HCD: &str = "BSA-FT-HCD.mzML";
const MSX: &str = "FT-HCD-MSX.mzML";

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!("rb-review2-{}-{tag}", std::process::id()));
        let _ = std::fs::remove_dir_all(&p);
        std::fs::create_dir_all(&p).unwrap();
        Scratch(p)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
    /// The small ProteoWizard file `source`, as `name` and with the run id `run`.
    fn input(&self, source: &str, name: &str, run: &str) -> Vec<u8> {
        let from = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data/mini-parity/inputs")
            .join(source);
        let id = source.trim_end_matches(".mzML");
        let text = std::fs::read_to_string(from).unwrap();
        let renamed = text.replace(&format!("<run id=\"{id}\""), &format!("<run id=\"{run}\""));
        assert!(renamed.contains(&format!("<run id=\"{run}\"")));
        std::fs::create_dir_all(self.path(name).parent().unwrap()).unwrap();
        std::fs::write(self.path(name), &renamed).unwrap();
        renamed.into_bytes()
    }
    fn bytes(&self, name: &str) -> Vec<u8> {
        std::fs::read(self.path(name)).unwrap()
    }
    fn convert(&self, args: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_rawbridge"))
            .arg("convert")
            .args(args.split_whitespace())
            .current_dir(&self.0)
            .output()
            .unwrap()
    }
    fn report(&self) -> Value {
        serde_json::from_slice(&self.bytes("r.json")).unwrap()
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn said(o: &Output) -> String {
    String::from_utf8_lossy(&[&o.stdout[..], &o.stderr[..]].concat()).into_owned()
}

#[test]
fn a_merged_file_does_not_replace_an_input() {
    let s = Scratch::new("merge-input");
    let one = s.input(HCD, "run.mzML", "run");
    let two = s.input(MSX, "run_2.mzML", "run_2");
    let o = s.convert("run.mzML run_2.mzML --merge");
    assert!(s.bytes("run.mzML") == one && s.bytes("run_2.mzML") == two);
    assert_ne!(o.status.code(), Some(0));
    assert!(
        said(&o).contains("would replace the input run.mzML"),
        "{}",
        said(&o)
    );
    // another folder is fine
    assert_eq!(
        s.convert("run.mzML run_2.mzML --merge -o out")
            .status
            .code(),
        Some(0)
    );
    assert!(s.path("out/run.mzML").is_file());
}

#[test]
fn an_output_does_not_replace_a_later_input() {
    let s = Scratch::new("later-input");
    s.input(HCD, "in/run.mzML", "run");
    assert!(s.convert("in/run.mzML --mgf").status.success());
    let later = s.input(MSX, "run.mzML", "run");
    let o = s.convert("run.mgf run.mzML --mzML");
    assert!(s.bytes("run.mzML") == later, "{}", said(&o));
    assert_ne!(o.status.code(), Some(0));
    assert!(
        said(&o).contains("would replace the input run.mzML"),
        "{}",
        said(&o)
    );
}

#[cfg(unix)]
#[test]
fn an_output_does_not_replace_an_input_behind_a_link() {
    let s = Scratch::new("link");
    s.input(HCD, "a.mzML", "a");
    let other = s.input(MSX, "b.mzML", "b");
    std::fs::create_dir(s.path("out")).unwrap();
    std::os::unix::fs::symlink(s.path("b.mzML"), s.path("out/a.mzML")).unwrap();
    let o = s.convert("a.mzML b.mzML -o out");
    assert!(s.bytes("b.mzML") == other, "{}", said(&o));
    assert_ne!(o.status.code(), Some(0));
}

#[test]
fn an_output_does_not_replace_an_earlier_one() {
    let s = Scratch::new("earlier-output");
    s.input(HCD, "a/run.mzML", "run");
    s.input(MSX, "b/run.mzML", "run");
    s.input(MSX, "c/other.mzML", "other");
    assert!(s.convert("a/run.mzML -o alone").status.success());
    let o = s.convert("a/run.mzML b/run.mzML c/other.mzML -o out --report r.json");
    // the first stays, the second is an error, and the third is still converted
    assert_eq!(o.status.code(), Some(1), "{}", said(&o));
    let spectra = |name: &str| {
        String::from_utf8(s.bytes(name))
            .unwrap()
            .matches("<spectrum ")
            .count()
    };
    assert!(
        String::from_utf8(s.bytes("out/run.mzML"))
            .unwrap()
            .contains("BSA-FT-HCD.raw")
    );
    assert_eq!(spectra("out/run.mzML"), spectra("alone/run.mzML"));
    assert!(s.path("out/other.mzML").is_file());
    let report = s.report();
    let status: Vec<_> = report["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| &f["status"])
        .collect();
    assert_eq!(status, ["ok", "error", "ok"]);
    // a second command may replace the outputs of the first, as msconvert does
    assert!(s.convert("a/run.mzML -o out").status.success());
}

#[test]
fn outfile_is_the_name_of_one_file() {
    let s = Scratch::new("outfile");
    s.input(HCD, "one.mzML", "one");
    s.input(MSX, "two.mzML", "two");
    let o = s.convert("one.mzML two.mzML --outfile x -o out");
    assert_ne!(o.status.code(), Some(0), "{}", said(&o));
    assert!(!s.path("out/x.mzML").exists());
    assert!(s.convert("one.mzML --outfile x -o out").status.success());
    assert!(
        s.convert("one.mzML two.mzML --merge --outfile y -o out")
            .status
            .success()
    );
}

#[test]
fn an_output_does_not_replace_the_report() {
    let s = Scratch::new("report");
    s.input(HCD, "in/run.mzML", "run");
    let o = s.convert("in/run.mzML -o . --report run.mzML");
    assert_ne!(o.status.code(), Some(0), "{}", said(&o));
    let report: Value = serde_json::from_slice(&s.bytes("run.mzML")).unwrap();
    assert_eq!(report["totals"]["error"], 1);
}

#[test]
fn merged_mzxml_is_refused() {
    let s = Scratch::new("merge-mzxml");
    s.input(HCD, "a.mzML", "a");
    s.input(MSX, "b.mzML", "b");
    let o = s.convert("a.mzML b.mzML --merge --mzXML -o out --report r.json");
    assert_ne!(o.status.code(), Some(0), "{}", said(&o));
    assert!(
        said(&o).contains("--merge cannot write mzXML"),
        "{}",
        said(&o)
    );
    assert_eq!(std::fs::read_dir(s.path("out")).unwrap().count(), 0);
    assert_eq!(s.report()["totals"]["spectra"], 0);
}

/// Every format: the report has the number of spectra that are in the file, also where the format
/// leaves some out.
#[test]
fn the_report_counts_what_is_in_the_file() {
    let s = Scratch::new("counts");
    s.input(MSX, "a.mzML", "a");
    s.input("IT-HCD-SPS.mzML", "b.mzML", "b");
    let total = |options: &str| {
        let o = s.convert(&format!("b.mzML -o out --report r.json {options}"));
        assert!(o.status.success(), "{options}: {}", said(&o));
        let report = s.report();
        let t = &report["totals"];
        (
            t["spectra"].as_u64().unwrap(),
            t["chromatograms"].as_u64().unwrap(),
        )
    };
    let all = total("--mzML");
    assert!(all.0 > 0 && all.1 > 0, "{all:?}");
    for format in ["--text", "--mzMLb", "--mzPeak"] {
        assert_eq!(total(format), all, "{format}");
    }
    let count = |name: &str, what: &str| {
        String::from_utf8_lossy(&s.bytes(name))
            .matches(what)
            .count() as u64
    };
    assert_eq!(total("--mzXML"), (count("out/b.mzXML", "<scan "), 0));
    assert_eq!(total("--mgf"), (count("out/b.mgf", "BEGIN IONS"), 0));
    assert_eq!(total("--ms2"), (count("out/b.ms2", "\nS\t"), 0));
    assert_eq!(total("--ms1"), (count("out/b.ms1", "\nS\t"), 0));

    // a spectrum of another source file than the run's is not written to mzXML
    let text = String::from_utf8(s.bytes("a.mzML")).unwrap();
    let source = r#"<sourceFile id="RAW1""#;
    assert!(text.contains(source));
    let at = text.find("<sourceFile ").unwrap();
    let end = text.find("</sourceFile>").unwrap() + "</sourceFile>".len();
    let second = text[at..end].replace("RAW1", "RAW2");
    let text = format!("{}{second}{}", &text[..end], &text[end..]).replacen(
        "<spectrum ",
        "<spectrum sourceFileRef=\"RAW2\" ",
        1,
    );
    std::fs::write(s.path("b.mzML"), text).unwrap();
    let mzxml = total("--mzXML --outfile b");
    assert_eq!(mzxml.0, count("out/b.mzXML", "<scan "));
    assert!(mzxml.0 < total("--mzML --outfile b").0);
}

/// `text` with every `ü` as one byte, under an XML declaration that names `encoding`.
fn single_byte(text: &str, encoding: &str) -> Vec<u8> {
    let body = &text[text.find("?>").unwrap() + 2..];
    let text = format!("<?xml version=\"1.0\" encoding=\"{encoding}\"?>{body}");
    text.chars()
        .map(|c| match c {
            '–' => 0x96,
            c => u8::try_from(u32::from(c)).unwrap(),
        })
        .collect()
}

#[test]
fn single_byte_encodings_are_read_as_declared() {
    let s = Scratch::new("encoding");
    s.input(HCD, "utf8.mzML", "run");
    let text = String::from_utf8(s.bytes("utf8.mzML")).unwrap();
    let umlaut = text.replace("name=\"BSA-FT-HCD.raw\"", "name=\"Müller.raw\"");
    assert_ne!(text, umlaut);
    std::fs::write(s.path("utf8.mzML"), &umlaut).unwrap();
    assert!(
        s.convert("utf8.mzML --mzXML -o x --outfile utf8")
            .status
            .success()
    );
    let mzxml = String::from_utf8(s.bytes("x/utf8.mzXML")).unwrap();
    assert!(mzxml.contains("Müller"));
    for (name, text) in [("latin.mzML", &umlaut), ("latin.mzXML", &mzxml)] {
        for (encoding, letter) in [("ISO-8859-1", "ü"), ("windows-1252", "–")] {
            std::fs::write(
                s.path(name),
                single_byte(&text.replace("ü", letter), encoding),
            )
            .unwrap();
            let o = s.convert(&format!("{name} -o out --outfile back"));
            assert!(o.status.success(), "{name} {encoding}: {}", said(&o));
            let back = String::from_utf8(s.bytes("out/back.mzML")).unwrap();
            assert!(
                back.contains(&format!("M{letter}ller")),
                "{name} {encoding}"
            );
        }
        // UTF-8 stays what it is under that declaration: mzXML files are written so
        std::fs::write(s.path(name), text.replacen("utf-8", "ISO-8859-1", 1)).unwrap();
        assert!(
            s.convert(&format!("{name} -o out --outfile back"))
                .status
                .success()
        );
        assert!(
            String::from_utf8(s.bytes("out/back.mzML"))
                .unwrap()
                .contains("Müller")
        );
        // and is still required without one
        let undeclared = single_byte(text, "UTF-8");
        std::fs::write(s.path(name), undeclared).unwrap();
        assert!(
            !s.convert(&format!("{name} -o out --outfile back"))
                .status
                .success()
        );
    }
}

/// The name of a real file, which is also a pattern for another one.
#[test]
fn a_name_with_brackets_is_a_file() {
    let s = Scratch::new("brackets");
    s.input(HCD, "1[Pool1]n.mzML", "wanted");
    s.input(MSX, "1Pn.mzML", "other");
    let o = s.convert("1[Pool1]n.mzML -o out");
    assert!(o.status.success(), "{}", said(&o));
    assert!(s.path("out/wanted.mzML").is_file() && !s.path("out/other.mzML").exists());
    // without such a file it is a pattern, except on Windows
    std::fs::remove_file(s.path("1[Pool1]n.mzML")).unwrap();
    let o = s.convert("1[Pool1]n.mzML -o out");
    assert_eq!(o.status.success(), cfg!(not(windows)), "{}", said(&o));
}

/// One changed byte in a member of an mzPeak archive.
#[test]
fn a_damaged_mzpeak_member_is_an_error() {
    let s = Scratch::new("mzpeak");
    s.input(HCD, "a.mzML", "a");
    assert!(s.convert("a.mzML --mzPeak").status.success());
    let whole = s.bytes("a.mzpeak");
    assert!(s.convert("a.mzpeak -o out").status.success());
    let find = |name: &[u8]| {
        // the local header: signature, 22 bytes up to the name, name length and extra length
        (0..whole.len() - 30)
            .find(|&i| whole[i..].starts_with(b"PK\x03\x04") && whole[i + 30..].starts_with(name))
            .map(|i| i + 30 + name.len())
    };
    let index = find(b"mzpeak_index.json").unwrap();
    let digit = (index..).find(|&i| whole[i].is_ascii_digit()).unwrap();
    let mut damaged = whole.clone();
    damaged[digit] = if damaged[digit] == b'1' { b'2' } else { b'1' };
    std::fs::write(s.path("b.mzpeak"), damaged).unwrap();
    let o = s.convert("b.mzpeak -o out");
    assert!(!o.status.success());
    assert!(said(&o).contains("CRC-32"), "{}", said(&o));

    // signal data, which are not read when the archive is opened
    let data = find(b"spectra_data.parquet")
        .or_else(|| find(b"spectra_peaks.parquet"))
        .unwrap();
    let mut wrong = 0;
    for i in (data + 4..data + 400).step_by(7) {
        let mut damaged = whole.clone();
        damaged[i] ^= 1;
        std::fs::write(s.path("b.mzpeak"), damaged).unwrap();
        wrong += usize::from(s.convert("b.mzpeak -o out").status.success());
    }
    assert_eq!(wrong, 0, "damaged signal data were read without an error");
}
