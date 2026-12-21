// Ported from ProteoWizard pwiz/data/proteome/Peptide.cpp (Peptide::Impl::parse with
// ModificationParsing_ByMass, Fragmentation), AminoAcid.cpp (residue formulas),
// pwiz/utility/chemistry/Chemistry.cpp (Formula mass summation order) and ChemistryData.cpp
// (C, H, N, O, S, Se isotopes) at ed8dc8a (Apache-2.0). See NOTICE.

//! Theoretical fragment ion m/z values for a peptide sequence with
//! modifications written by mass in parentheses, e.g. `PEPM(15.994915)IDE`.

use crate::error::{FilterError, Result};
use rawbridge_msdata::model::LexicalCast;

/// pwiz `chemistry::Proton`.
const PROTON: f64 = 1.00727646688;

// monoisotopes (most abundant isotope) from pwiz ChemistryData.cpp
const C: f64 = 12.0;
const H: f64 = 1.0078250321;
const N: f64 = 14.0030740052;
const O: f64 = 15.9949146221;
const S: f64 = 31.97207069;
const SE: f64 = 79.9165218;

/// Mass of a formula "C<c> H<h> N<n> O<o> S<s>" summed in pwiz's parse order.
fn chnos(c: f64, h: f64, n: f64, o: f64, s: f64) -> f64 {
    let mut m = 0.0;
    m += C * c;
    m += H * h;
    m += N * n;
    m += O * o;
    m += S * s;
    m
}

/// pwiz `AminoAcid::Info::record(symbol).residueFormula.monoisotopicMass()`;
/// unknown symbols throw pwiz's runtime error.
pub(crate) fn residue_mono_mass(symbol: u8) -> Result<f64> {
    Ok(match symbol {
        b'A' => chnos(3.0, 5.0, 1.0, 1.0, 0.0),
        b'C' => chnos(3.0, 5.0, 1.0, 1.0, 1.0),
        b'D' => chnos(4.0, 5.0, 1.0, 3.0, 0.0),
        b'E' => chnos(5.0, 7.0, 1.0, 3.0, 0.0),
        b'F' => chnos(9.0, 9.0, 1.0, 1.0, 0.0),
        b'G' => chnos(2.0, 3.0, 1.0, 1.0, 0.0),
        b'H' => chnos(6.0, 7.0, 3.0, 1.0, 0.0),
        b'I' => chnos(6.0, 11.0, 1.0, 1.0, 0.0),
        b'K' => chnos(6.0, 12.0, 2.0, 1.0, 0.0),
        b'L' => chnos(6.0, 11.0, 1.0, 1.0, 0.0),
        b'M' => chnos(5.0, 9.0, 1.0, 1.0, 1.0),
        b'N' => chnos(4.0, 6.0, 2.0, 2.0, 0.0),
        b'P' => chnos(5.0, 7.0, 1.0, 1.0, 0.0),
        b'Q' => chnos(5.0, 8.0, 2.0, 2.0, 0.0),
        b'R' => chnos(6.0, 12.0, 4.0, 1.0, 0.0),
        b'S' => chnos(3.0, 5.0, 1.0, 2.0, 0.0),
        b'T' => chnos(4.0, 7.0, 1.0, 2.0, 0.0),
        b'V' => chnos(5.0, 9.0, 1.0, 1.0, 0.0),
        b'W' => chnos(11.0, 10.0, 2.0, 1.0, 0.0),
        b'Y' => chnos(9.0, 9.0, 1.0, 2.0, 0.0),
        b'U' => {
            // "C3 H5 N1 O1 Se1"
            let mut m = 0.0;
            m += C * 3.0;
            m += H * 5.0;
            m += N * 1.0;
            m += O * 1.0;
            m += SE * 1.0;
            m
        }
        b'B' => chnos(4.0, 6.0, 2.0, 2.0, 0.0),
        b'Z' => chnos(5.0, 8.0, 2.0, 2.0, 0.0),
        b'X' => chnos(5.0, 6.0, 1.0, 1.0, 0.0),
        _ => {
            return Err(FilterError::runtime(format!(
                "[AminoAcid::Info] Invalid amino acid symbol: {}",
                symbol as char
            )));
        }
    })
}

// pwiz Fragmentation::Impl::StaticData formulas (monoisotopic)
/// `Formula("C-1O-1")` (parse order C, O).
fn a_mass() -> f64 {
    let mut m = 0.0;
    m += -C; // C * -1
    m += -O; // O * -1
    m
}
/// `Formula("")`.
const B_MASS: f64 = 0.0;
/// `Formula("N1H3")` (parse order N, H).
fn c_mass() -> f64 {
    let mut m = 0.0;
    m += N * 1.0;
    m += H * 3.0;
    m
}
/// `Formula("H2O1")` (parse order H, O).
fn y_mass() -> f64 {
    let mut m = 0.0;
    m += H * 2.0;
    m += O * 1.0;
    m
}
/// `Formula("N-1H-3") + Formula("H2O1")`: recomputed in element order C, H, O, N.
fn z_mass() -> f64 {
    let mut m = 0.0;
    m += -H; // H * -1
    m += O * 1.0;
    m += -N; // N * -1
    m
}

/// Key of pwiz `ModificationMap`: N-terminus, residue offset, C-terminus.
const N_TERMINUS: i64 = i32::MIN as i64;

/// pwiz `Peptide(sequence, ModificationParsing_ByMass, ModificationDelimiter_Parentheses)`
/// followed by `fragmentation(true, true)`.
pub(crate) struct Fragmentation {
    masses: Vec<f64>,
    n_terminal_delta_mass: f64,
    c_terminal_delta_mass: f64,
    max_length: usize,
}

/// pwiz `Peptide::Impl::parse` (ByMass, parentheses): returns the bare
/// sequence and the (offset, monoisotopic delta) modifications in map order.
/// A parse failure leaves the partly stripped sequence, as pwiz does.
fn parse_by_mass(sequence: &str) -> (Vec<u8>, Vec<(i64, f64)>) {
    let mut seq: Vec<u8> = sequence.as_bytes().to_vec();
    let mut mods: Vec<(i64, f64)> = Vec::new();
    let mut i: usize = 0;
    'outer: while i < seq.len() {
        if seq[i] == b'(' {
            let mut j = i + 1;
            while j < seq.len() {
                if seq[j] == b')' {
                    // parseModByMass
                    let offset = if i == 0 { N_TERMINUS } else { i as i64 - 1 };
                    let mass_str = String::from_utf8_lossy(&seq[i + 1..j]).into_owned();
                    let tokens: Vec<&str> = mass_str.split(',').collect();
                    let mono = match tokens.len() {
                        1 => f64::lexical_cast(&mass_str)
                            .ok()
                            .filter(|_| f64::lexical_cast(&mass_str).is_ok()),
                        2 => f64::lexical_cast(tokens[0])
                            .ok()
                            .filter(|_| f64::lexical_cast(tokens[1]).is_ok()),
                        _ => None,
                    };
                    let Some(mono) = mono else {
                        // pwiz throws; parse() catches it and stops
                        break 'outer;
                    };
                    mods.push((offset, mono));
                    seq.drain(i..=j);
                    // --i; then the outer ++i
                    continue 'outer;
                } else if j + 1 == seq.len() {
                    // "Modification started but not ended": parse() catches it and stops
                    break 'outer;
                }
                j += 1;
            }
            // '(' is the last character: the inner loop never runs
        }
        i += 1;
    }
    // ModificationMap is a std::map<int, ModificationList>: stable order by offset
    mods.sort_by_key(|&(offset, _)| offset);
    (seq, mods)
}

impl Fragmentation {
    /// Parses `sequence` and builds the monoisotopic, modified fragmentation.
    pub(crate) fn new(sequence: &str) -> Result<Self> {
        let (seq, mods) = parse_by_mass(sequence);
        let mut n_terminal_delta_mass = 0.0;
        let mut it = mods.iter().peekable();
        while let Some(&&(offset, delta)) = it.peek() {
            if offset != N_TERMINUS {
                break;
            }
            n_terminal_delta_mass += delta;
            it.next();
        }
        let mut mass = 0.0;
        let mut masses = Vec::with_capacity(seq.len());
        for (i, &c) in seq.iter().enumerate() {
            mass += residue_mono_mass(c)?;
            while let Some(&&(offset, delta)) = it.peek() {
                if offset != i as i64 {
                    break;
                }
                mass += delta;
                it.next();
            }
            masses.push(mass);
        }
        Ok(Fragmentation {
            masses,
            n_terminal_delta_mass,
            c_terminal_delta_mass: 0.0,
            max_length: seq.len(),
        })
    }

    fn f(&self, length: usize) -> f64 {
        if length == 0 {
            0.0
        } else {
            self.masses[length - 1]
        }
    }

    fn back(&self) -> f64 {
        // masses.back() on an empty vector is undefined in pwiz; callers never reach it
        self.masses.last().copied().unwrap_or(0.0)
    }

    fn n_ion(&self, length: usize, charge: usize, ion_mass: f64) -> f64 {
        (self.n_terminal_delta_mass + self.f(length) + ion_mass + PROTON * charge as f64)
            / charge as f64
    }

    fn c_ion(&self, length: usize, charge: usize, ion_mass: f64) -> f64 {
        (self.c_terminal_delta_mass + self.back() - self.f(self.max_length - length)
            + ion_mass
            + PROTON * charge as f64)
            / charge as f64
    }

    /// pwiz `Fragmentation::a(length, charge)` (charge > 0).
    pub(crate) fn a(&self, length: usize, charge: usize) -> f64 {
        self.n_ion(length, charge, a_mass())
    }
    /// pwiz `Fragmentation::b(length, charge)` (charge > 0).
    pub(crate) fn b(&self, length: usize, charge: usize) -> f64 {
        self.n_ion(length, charge, B_MASS)
    }
    /// pwiz `Fragmentation::c(length, charge)` (charge > 0, length < peptide length).
    pub(crate) fn c(&self, length: usize, charge: usize) -> f64 {
        self.n_ion(length, charge, c_mass())
    }
    /// pwiz `Fragmentation::y(length, charge)` (charge > 0).
    pub(crate) fn y(&self, length: usize, charge: usize) -> f64 {
        self.c_ion(length, charge, y_mass())
    }
    /// pwiz `Fragmentation::z(length, charge)` (charge > 0).
    pub(crate) fn z(&self, length: usize, charge: usize) -> f64 {
        self.c_ion(length, charge, z_mass())
    }
}
