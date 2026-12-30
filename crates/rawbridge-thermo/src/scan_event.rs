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

/// Flag on a reaction word: a further activation of the previous reaction's precursor,
/// rendered chained in the filter (`766.3613@etd123.04@hcd28.00`). Observed only on the
/// supplemental step of EThcD (word 4107 = 11 | flag) and ETciD (4097 = 1 | flag) in
/// PXD070496 (ProteomeTools, Orbitrap Fusion Lumos, RAW format 66).
const CHAINED: u32 = 0x1000;

impl Reaction {
    /// The activation the reaction word (`unknown_long1`) names; `None` for any other word, and for
    /// 12, which TSQ SRM reactions have. Each word was compared with msconvert's output, but for 29.
    pub fn activation(&self) -> Option<crate::Activation> {
        use crate::Activation as A;
        Some(match self.unknown_long1 & !CHAINED {
            1 => A::CID,
            // LTQ FT, version 62 (MSV000081157), at MS2 and as last step of MS4
            5 => A::ECD,
            9 => A::ETD,
            11 => A::HCD,
            // Orbitrap Eclipse (MSV000092002)
            17 => A::PTR,
            // Fusion Lumos (MSV000102883)
            23 => A::UVPD,
            29 => A::IRMPD,
            _ => return None,
        })
    }

    /// Whether the reaction is a further activation of the previous reaction's precursor.
    pub fn is_chained(&self) -> bool {
        self.unknown_long1 & CHAINED != 0
    }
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
    /// Shared by the scans of a run whose preambles are equal.
    pub bytes: std::sync::Arc<[u8]>,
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

    /// Supplemental activation flag, the filter token "sa": byte 120, `true` only for 1. Preambles
    /// before version 63 have no such byte.
    ///
    /// 0 on plain ETD scans and 1 on the EThcD and ETciD scans of the same files (PRIDE PXD070496,
    /// Fusion Lumos); 1 on ETD scans with one reaction whose method says "Supplemental Activation:
    /// Enabled" and whose msconvert filter has "sa" (PXD000312 and PXD000192, version 63;
    /// PXD000474, version 64). 0 on CID and HCD scans, 2 on Q Exactive, Exploris, Astral and TSQ
    /// files. Byte 24 is the same on MS1 and MS2 events, so it cannot carry the method.
    pub fn has_supplemental_activation(&self) -> bool {
        self.bytes.get(120) == Some(&1)
    }
}

impl ScanEvent {
    /// Activation of an MS2 event from its reaction tags and the supplemental activation flag
    /// ([`ScanEventPreamble::has_supplemental_activation`]).
    ///
    /// Version 66: HCD and ETD, [`crate::Activation::EThcD`] and [`crate::Activation::ETciD`].
    /// Versions 63 and 64: ETD, with or without supplemental activation. Version 62: ECD. Everything
    /// else, CID included, is `None`; the raw reaction words are preserved.
    ///
    /// One ETD reaction with the flag is ETciD: an ion trap stores no second reaction, and
    /// msconvert writes a supplemental CID step (PXD000312, PXD000192, PXD000474).
    pub fn qualified_activation(&self, version: u32) -> Option<crate::Activation> {
        if self.preamble.ms_power() != Some(crate::MsPower::Ms2) {
            return None;
        }
        let tagged = match version {
            66 if self.preamble.bytes.len() == 136 => self.reaction_tag_activation(),
            // MassIVE MSV000081157 (LTQ FT); preambles of version 62 have no byte 120
            62 => match &self.reactions[..] {
                [only] if (only.unknown_long1, only.unknown_long2) == (5, 0) => {
                    return Some(crate::Activation::ECD)
                }
                _ => return None,
            },
            63 | 64 => {
                let etd = self.reaction_tag_activation() == Some(crate::Activation::ETD);
                return etd.then(|| self.etd_activation());
            }
            _ => return None,
        };
        match tagged {
            Some(crate::Activation::ETD) => Some(self.etd_activation()),
            Some(other) => Some(other),
            None => self.flagged_activation(),
        }
    }

    /// The supplemental step of an EThcD or ETciD MS2 event: HCD or CID, and its energy.
    ///
    /// Observed (Peng2021 Herceptin lysC/chymo, format 66, filter
    /// `... d sa Full ms2 449.3022@etd150.00 449.3022@hcd27.00 [...]`): the event has two
    /// reactions with the same precursor m/z, ETD (word 9) first and the supplemental HCD
    /// (word 11) second, and the supplemental activation flag set. msconvert writes one precursor with
    /// ETD + beam-type CID + supplemental beam-type CID, the ETD reaction's energy as collision
    /// energy and the HCD reaction's as supplemental collision energy. ETciD (word 1 second) takes
    /// the same pwiz path. An ion trap stores one ETD reaction and the flag alone: msconvert writes
    /// "sa" and a supplemental CID step of energy 0 (PXD000312, format 63; the method says
    /// "Supplemental Activation: Enabled"). The supplemental word may be chained (PXD070496:
    /// `766.3613@etd123.04@hcd28.00`, the same activation in msconvert). Any other shape is not a
    /// supplemental activation.
    pub fn supplemental_activation(&self) -> Option<(crate::Activation, f64)> {
        use crate::Activation as A;
        if self.preamble.ms_power() != Some(crate::MsPower::Ms2)
            || !self.preamble.has_supplemental_activation()
        {
            return None;
        }
        let (primary, supplemental) = match &self.reactions[..] {
            [only] => (only, None),
            [primary, supplemental] => (primary, Some(supplemental)),
            _ => return None,
        };
        if (primary.unknown_long1, primary.unknown_long2) != (9, 0) {
            return None;
        }
        let Some(second) = supplemental else {
            return Some((A::CID, 0.0));
        };
        if second.unknown_long2 != 0
            || primary.precursor_mz.to_bits() != second.precursor_mz.to_bits()
        {
            return None;
        }
        let kind = second.activation()?;
        matches!(kind, A::HCD | A::CID).then_some((kind, second.energy))
    }

    /// The reactions that isolate an ion: all but the supplemental step of EThcD and ETciD.
    pub fn isolations(&self) -> &[Reaction] {
        let n = self.reactions.len();
        let isolated = if self.supplemental_activation().is_some() {
            1
        } else {
            n
        };
        &self.reactions[..isolated.min(n)]
    }

    /// Whether the event isolates several ions at once (multiplexed, MSX): an MS2 scan with several
    /// reactions, or an MS1 or SIM scan with preamble byte 124 = 1 (the msx tSIM scans of PXD066444;
    /// 0 or 2 on every other scan observed). SPS masses are in the trailer, not here.
    pub fn is_multiplexed(&self) -> bool {
        match self.preamble.bytes.get(6) {
            Some(&level) if level > 1 => self.isolations().len() > usize::from(level) - 1,
            _ => self.preamble.bytes.get(124) == Some(&1),
        }
    }

    /// The activation of a level-`level` scan's own fragmentation stage and its collision energy, as
    /// msconvert has them: the last stage of an MSn chain, the first ion of a multiplexed scan.
    ///
    /// SRM reactions (word 12) name no method, and msconvert writes CID. The energy of an ETD, ECD,
    /// UVPD, PTR or IRMPD reaction (a reaction time, for ETD) is no collision energy, and neither
    /// here nor in msconvert's output; of EThcD and ETciD this is the supplemental step's.
    pub(crate) fn stage_activation(
        &self,
        level: u32,
        version: u32,
    ) -> (Option<crate::Activation>, Option<f64>) {
        use crate::Activation as A;
        let stage = level
            .checked_sub(2)
            .and_then(|i| self.reactions.get(i as usize));
        let reaction = || {
            let r = stage?;
            match (r.unknown_long1, r.unknown_long2) {
                (12, 0) if self.preamble.scan_type() == Some(crate::ScanType::Srm) => Some(A::CID),
                (_, 0) => r.activation(),
                _ => None,
            }
        };
        let activation = self.qualified_activation(version).or_else(reaction);
        let energy = match activation {
            Some(A::CID | A::HCD) => stage.map(|r| r.energy),
            Some(A::EThcD | A::ETciD) => self.supplemental_activation().map(|(_, energy)| energy),
            _ => None,
        };
        (activation, energy.filter(|e| e.is_finite() && *e > 0.0))
    }

    /// ETD, or ETciD when its only reaction has the supplemental activation flag.
    fn etd_activation(&self) -> crate::Activation {
        if self.preamble.has_supplemental_activation() && self.reactions.len() == 1 {
            crate::Activation::ETciD
        } else {
            crate::Activation::ETD
        }
    }

    /// Activation from the reaction tag of a qualified v66 layout.
    fn reaction_tag_activation(&self) -> Option<crate::Activation> {
        let first = self.reactions.first()?;
        // One HCD reaction may have 1 in the second tag word: the MS2 scans of Q Exactive all-ion
        // fragmentation (MetaboLights MTBLS3415, MTBLS4938) and a Q Exactive UHMR scan of 5000 m/z
        // width (MassIVE MSV000100579). msconvert writes "@hcd" for all three.
        if self.reactions.len() == 1 && (first.unknown_long1, first.unknown_long2) == (11, 1) {
            return Some(crate::Activation::HCD);
        }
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

    /// Activation from the supplemental activation flag, for events whose reaction tags are
    /// unresolved: only electron transfer has supplemental activation.
    ///
    /// The flag is only read when byte 24 holds a named activation code,
    /// which is HCD (1) or CID (4) and nothing else: misread scan events also
    /// set it, mostly with byte 24 zero or out of range (upstream OpenTFRaw
    /// 47e2b76), and no public source documents the other codes (upstream
    /// OpenTFRaw eb79dff).
    fn flagged_activation(&self) -> Option<crate::Activation> {
        if !self.preamble.has_supplemental_activation()
            || !crate::Activation::from_byte(self.preamble.activation_byte())
                .is_some_and(|activation| activation.is_named_code())
        {
            return None;
        }
        if self.has_supplemental_reaction() {
            Some(crate::Activation::EThcD)
        } else if self.has_supplemental_cid_reaction() {
            Some(crate::Activation::ETciD)
        } else {
            Some(self.etd_activation())
        }
    }

    /// ETD (tag 9) then CID (tag 1, or 4097 with flag 0x1000) at the same precursor m/z: ETciD
    /// (PXD070496 scan 417).
    pub(crate) fn has_supplemental_cid_reaction(&self) -> bool {
        matches!(
            &self.reactions[..],
            [etd, cid] if etd.unknown_long1 == 9
                && matches!(cid.unknown_long1, 1 | 0x1001)
                && etd.unknown_long2 == 0
                && cid.unknown_long2 == 0
                && etd.precursor_mz > 0.0
                && etd.precursor_mz.to_bits() == cid.precursor_mz.to_bits()
        )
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
    /// Ion traps store one ETD reaction and the flag alone: ETciD, not this.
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
