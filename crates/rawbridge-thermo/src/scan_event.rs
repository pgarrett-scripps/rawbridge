/// Precursor reaction info for MS2+ scans (32 bytes).
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct Reaction {
    pub precursor_mz: f64,
    pub unknown_double: f64,
    pub energy: f64,
    pub unknown_long1: u32,
    pub unknown_long2: u32,
}

/// M/z acquisition range.
#[derive(Debug)]
#[non_exhaustive]
pub struct FractionCollector {
    pub low_mz: f64,
    pub high_mz: f64,
}

/// Scan event preamble - byte array encoding scan parameters.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct ScanEventPreamble {
    pub bytes: Vec<u8>,
}

/// Complete scan event.
#[derive(Debug, Default)]
#[non_exhaustive]
pub struct ScanEvent {
    pub preamble: ScanEventPreamble,
    pub reactions: Vec<Reaction>,
    pub fraction_collectors: Vec<FractionCollector>,
    pub coefficients: Vec<f64>,
    /// Source fragmentation (in-source CID) values, in volts: the "sid=" filter token and
    /// pwiz's "source offset voltage". Read from the self-describing v66 event layout only
    /// (empty elsewhere); scans 2 and 3 of the pwiz source_cid_test_3scans fixture hold 10
    /// and 20.
    pub source_fragmentations: Vec<f64>,
}

impl ScanEventPreamble {
    pub(crate) fn size_for_version(version: u32) -> usize {
        match version {
            0..=8 => 41,
            57 | 60 => 80,
            62 => 120,
            63 | 64 => 128,
            _ => 136, // v66+
        }
    }

    /// Polarity: byte 4.
    pub fn polarity(&self) -> Option<crate::Polarity> {
        self.bytes
            .get(4)
            .and_then(|&b| crate::Polarity::from_byte(b))
    }

    /// Scan mode (centroid/profile): byte 5.
    pub fn scan_mode(&self) -> Option<crate::ScanMode> {
        self.bytes
            .get(5)
            .and_then(|&b| crate::ScanMode::from_byte(b))
    }

    /// MS power: byte 6.
    pub fn ms_power(&self) -> Option<crate::MsPower> {
        self.bytes
            .get(6)
            .and_then(|&b| crate::MsPower::from_byte(b))
    }

    /// Scan type: byte 7.
    pub fn scan_type(&self) -> Option<crate::ScanType> {
        self.bytes
            .get(7)
            .and_then(|&b| crate::ScanType::from_byte(b))
    }

    /// Dependent scan flag: byte 10.
    pub fn is_dependent(&self) -> bool {
        self.bytes.get(10).copied() == Some(1)
    }

    /// Legacy nondependent-MS2 heuristic, not a DIA classification.
    /// Targeted and other acquisitions can also set this combination.
    pub fn is_dia(&self) -> bool {
        let ms_power = self.bytes.get(6).copied().unwrap_or(0);
        ms_power >= 2 && !self.is_dependent()
    }

    /// Ionization mode: byte 11.
    pub fn ionization(&self) -> Option<crate::Ionization> {
        self.bytes
            .get(11)
            .and_then(|&b| crate::Ionization::from_byte(b))
    }

    /// Qualified activation method, currently unavailable.
    /// The legacy byte-24 lookup disagrees with independent ETD references.
    /// Use [`Self::activation_byte`] to retain the raw value for diagnostics.
    pub fn activation(&self) -> Option<crate::Activation> {
        None
    }

    /// Wideband flag: byte 32, `true` only for 1. The Finnigan Perl module
    /// (Gene Selkov, `Finnigan::ScanEventPreamble`) names this byte
    /// "wideband" with 0 = off, 1 = on, 2 = undefined.
    pub fn is_wideband(&self) -> bool {
        self.bytes.get(32).copied() == Some(1)
    }

    /// Analyzer type: byte 40.
    pub fn analyzer(&self) -> Option<crate::Analyzer> {
        self.bytes
            .get(40)
            .and_then(|&b| crate::Analyzer::from_byte(b))
    }

    /// Raw value of the activation byte (byte 24). Useful for diagnostics when
    /// `activation()` returns `None` (unrecognised code).
    pub fn activation_byte(&self) -> u8 {
        self.bytes.get(24).copied().unwrap_or(0)
    }

    /// Electron-transfer flag: byte 120 of a 136-byte (version 66) preamble,
    /// `true` only for 1.
    ///
    /// Byte 24 is identical on the MS1 and MS2 events of electron-transfer
    /// files, so it cannot carry the method. The evidence for byte 120 is
    /// upstream OpenTFRaw commit 47e2b76 (see ATTRIBUTION.md), which reports
    /// it as 1 on all 10,836 MS2 events and 0 on every MS1 event of the
    /// PRIDE PXD006767 Orbitrap Velos Pro files whose embedded method says
    /// "Activation Type: ETD"; 1 on all 59,034 MS2 events of the PXD077396
    /// and PXD070648 files whose method says "Is EThcD Active = True"; 0 on
    /// Velos-family and tribrid files declaring only CID or HCD; and 2 on
    /// Q Exactive, Exploris and Astral files.
    ///
    /// Version 63 and 64 preambles also have a byte 120, but no file of
    /// those versions is known to use electron transfer, so it is not read
    /// there. [`ScanEvent::qualified_activation`] additionally requires that
    /// byte 24 hold a named activation code, because misread scan events
    /// also show 1 here, mostly with byte 24 zero or out of range.
    pub fn is_electron_transfer(&self) -> bool {
        self.bytes.len() == 136 && self.bytes.get(120) == Some(&1)
    }
}

impl ScanEvent {
    /// Activation supported by independent v66 HCD and ETD references.
    /// The byte-24 preamble value is identical for both methods. The reaction
    /// tag distinguishes them in the qualified v66 layouts. Other tags and
    /// mixed reactions remain unknown. Raw reaction words are preserved.
    ///
    /// The reaction tag is tried first and its result is returned unchanged,
    /// so no scan that already resolves keeps a different method. Only an
    /// event the tag leaves unresolved falls through to the preamble
    /// electron-transfer flag ([`ScanEventPreamble::is_electron_transfer`]),
    /// which yields [`crate::Activation::ETD`], or
    /// [`crate::Activation::EThcD`] when a supplemental reaction accompanies
    /// it ([`Self::has_supplemental_reaction`]).
    pub fn qualified_activation(&self, version: u32) -> Option<crate::Activation> {
        if version != 66
            || self.preamble.bytes.len() != 136
            || self.preamble.ms_power() != Some(crate::MsPower::Ms2)
        {
            return None;
        }
        self.reaction_tag_activation()
            .or_else(|| self.electron_transfer_activation())
    }

    /// Activation from the reaction tag of a qualified v66 layout.
    fn reaction_tag_activation(&self) -> Option<crate::Activation> {
        let first = self.reactions.first()?;
        if first.unknown_long2 != 0
            || self.reactions.iter().any(|reaction| {
                reaction.unknown_long1 != first.unknown_long1 || reaction.unknown_long2 != 0
            })
        {
            return None;
        }
        match first.unknown_long1 {
            9 => Some(crate::Activation::ETD),
            11 => Some(crate::Activation::HCD),
            _ => None,
        }
    }

    /// Activation from the preamble electron-transfer flag, for events whose
    /// reaction tag is unresolved.
    ///
    /// The flag is only read when byte 24 holds a named activation code,
    /// which is HCD (1) or CID (4) and nothing else: misread scan events also
    /// set it, mostly with byte 24 zero or out of range (upstream OpenTFRaw
    /// 47e2b76), and no public source documents the other codes (upstream
    /// OpenTFRaw eb79dff).
    fn electron_transfer_activation(&self) -> Option<crate::Activation> {
        if !self.preamble.is_electron_transfer()
            || !crate::Activation::from_byte(self.preamble.activation_byte())
                .is_some_and(|activation| activation.is_named_code())
        {
            return None;
        }
        if self.has_supplemental_reaction() {
            Some(crate::Activation::EThcD)
        } else {
            Some(crate::Activation::ETD)
        }
    }

    /// Whether this event carries a supplemental reaction, so that an
    /// electron-transfer event of this shape is EThcD. Two shapes qualify:
    ///
    /// - an Orbitrap readout with two or more reactions of which exactly one
    ///   carries a precursor m/z; the precursor-less reaction is the
    ///   supplemental step;
    /// - exactly two reactions, ETD (tag 9) then HCD (tag 11), with
    ///   bit-identical precursor m/z and zero second tag words. The Peng et
    ///   al. 2021 Herceptin acquisitions store EThcD this way (instrument
    ///   filter `FTMS + c NSI d sa Full ms2 449.3022@etd150.00
    ///   449.3022@hcd27.00`); the HCD reaction holds the supplemental energy.
    ///   The HCD tag may carry flag 0x1000 (4107): ProteomeTools PXD070496,
    ///   instrument filter `766.3613@etd123.04@hcd28.00`.
    ///
    /// The Orbitrap Velos Pro ETD files store one reaction per event and stay
    /// ETD.
    pub fn has_supplemental_reaction(&self) -> bool {
        let precursorless = self.preamble.analyzer() == Some(crate::Analyzer::FTMS)
            && self.reactions.len() >= 2
            && self
                .reactions
                .iter()
                .filter(|reaction| reaction.precursor_mz > 0.0)
                .count()
                == 1;
        let shared_precursor = matches!(
            &self.reactions[..],
            [etd, hcd] if etd.unknown_long1 == 9
                && (hcd.unknown_long1 == 11 || hcd.unknown_long1 == 0x100B)
                && etd.unknown_long2 == 0
                && hcd.unknown_long2 == 0
                && etd.precursor_mz > 0.0
                && etd.precursor_mz.to_bits() == hcd.precursor_mz.to_bits()
        );
        precursorless || shared_precursor
    }
}
