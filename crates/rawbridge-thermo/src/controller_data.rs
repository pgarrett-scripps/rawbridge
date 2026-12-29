//! Data of non-MS controllers (pump pressure, charged aerosol and other analog detector
//! channels): the instrument block after each controller's run header, and the per-scan
//! (time, value) points of an analog channel.
//!
//! Layouts are taken from public RAW files and checked against ProteoWizard's output for them
//! (PXD015669 QEHF1_09763_JB "Pump Pressure 1/2", MSV000096510 "CAD 1"; see
//! `docs/differences/reader-thermo.md` in rawbridge):
//!
//! - instrument block, right after a format 64+ run header: three `u32`, five pascal strings
//!   (name, model, serial number, software version, hardware version), three `u32` (zero in
//!   every file seen), then the axis label pascal string ("CAD_1 pA", "LoadingPump_Pressure
//!   bar", "bar");
//! - analog scan index: 72-byte entries, `u32` at +4 the 1-based scan number, `f64` time in
//!   minutes at +32 and `f64` value at +56. ProteoWizard's analog chromatograms equal these
//!   points (before its unit scaling), so the data packets are not read;
//! - PDA scan index (MSV000096510, a Vanquish PDA): the same 72-byte entries, with the low and
//!   high wavelength at +40 and +48, the total absorbance at +56 and, at +64, the `u64` offset
//!   from the data address of an 80-byte packet header: `u32` segment count (1), the range as
//!   two `u32` and as two `f64` at +16, `f64` wavelength step at +32, `f64` first wavelength
//!   at +40, two `f64` (0 and 1) at +48, `u32` point count at +64, and at +72 the `u64` offset
//!   of the `i32` samples. ProteoWizard's PDA spectra pair the samples with wavelengths from
//!   the first one, adding the step once per point.

use crate::binary_reader::BinaryReader;
use crate::error::{Error, Result};
use crate::reader::RawFileReader;
use crate::run_header::RunHeader;
use std::io::{Read, Seek};

/// Upper bound on the samples of one PDA spectrum (a full UV-Vis range at 0.1 nm is ~10^4).
const MAX_PDA_SAMPLES: u32 = 1 << 20;

/// Size of a format 64+ run header on disk, the offset of the instrument block after it.
const RUN_HEADER_SIZE_V64: u64 = 7576;
/// The same before format 64 (PXD000985: the Dionex channel blocks start here).
const RUN_HEADER_SIZE_V63: u64 = 7408;
/// Size of one analog scan index entry.
const ANALOG_INDEX_ENTRY: usize = 72;
/// The same before format 64, which has no 64-bit offset at the end (PXD000985).
const ANALOG_INDEX_ENTRY_V63: usize = 64;

/// The instrument block of a non-MS controller.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ControllerInstrument {
    /// Device name ("LoadingPump_Pressure", "CAD_1").
    pub name: String,
    /// Model ("Dionex.PumpNCS3500RS").
    pub model: String,
    /// Serial number field.
    pub serial_number: String,
    /// Software version field.
    pub software_version: String,
    /// Hardware version field.
    pub hardware_version: String,
    /// The three `u32` after the version strings, zero in every file seen.
    pub flags: [u32; 3],
    /// The second `u32` of the block's head. It goes with the channel's unit: 2 on an absorbance
    /// channel in mAU, 3 on pressure and temperature channels, 5 on a charged aerosol channel, 8 on
    /// the unlabelled pumps of LTQ Orbitrap Velos files.
    pub channel_code: u32,
    /// The axis label ProteoWizard tests to name the chromatogram ("CAD_1 pA" ends with "pA":
    /// "CAD n"; "LoadingPump_Pressure bar" contains "Pressure": "Pump Pressure n").
    pub axis_label: String,
}

/// One point of an analog controller channel.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AnalogPoint {
    /// Retention time in minutes.
    pub time: f64,
    /// Value in the channel's unit (bar for pump pressure; for charged aerosol, a value that
    /// ProteoWizard scales by 1e-6 to picoampere).
    pub value: f64,
}

/// The start of the instrument block of the controller whose run header is at `run_header_addr`: the
/// name, model, serial number and software version, the other fields empty.
///
/// What follows them is not the same in every mass spectrometer's block (PXD000312, LTQ XL, and the
/// Stellar file of ProteoWizard's tests: no axis label where analog channels have it), so it is not
/// read here.
pub(crate) fn read_instrument_names<R: Read + Seek>(
    r: &mut BinaryReader<R>,
    version: u32,
    run_header_addr: u64,
) -> Result<ControllerInstrument> {
    let size = if version >= 64 {
        RUN_HEADER_SIZE_V64
    } else {
        RUN_HEADER_SIZE_V63
    };
    r.seek_to(run_header_addr.saturating_add(size))?;
    r.read_u32()?;
    let channel_code = r.read_u32()?;
    r.read_u32()?;
    let name = r.read_pascal_text()?;
    let model = r.read_pascal_text()?;
    let serial_number = r.read_pascal_text()?;
    let software_version = r.read_pascal_text()?;
    Ok(ControllerInstrument {
        name,
        model,
        serial_number,
        software_version,
        hardware_version: String::new(),
        flags: [0; 3],
        channel_code,
        axis_label: String::new(),
    })
}

impl RawFileReader {
    fn controller_run_header<R: Read + Seek>(
        &self,
        r: &mut BinaryReader<R>,
        controller: usize,
    ) -> Result<(u64, RunHeader)> {
        let addr = *self
            .raw_file_info
            .preamble
            .run_header_addrs
            .get(controller)
            .filter(|&&a| a != 0)
            .ok_or(Error::CorruptData("no run header for this controller"))?;
        r.seek_to(addr)?;
        let rh = RunHeader::read(r, self.version)?;
        Ok((addr, rh))
    }

    /// The instrument block of controller `controller` (an index into the run header
    /// addresses, as in [`RawFileReader::controllers`]).
    pub fn controller_instrument<R: Read + Seek>(
        &self,
        source: &mut R,
        controller: usize,
    ) -> Result<ControllerInstrument> {
        let mut r = BinaryReader::new(source);
        let (addr, _) = self.controller_run_header(&mut r, controller)?;
        let mut instrument = read_instrument_names(&mut r, self.version, addr)?;
        instrument.hardware_version = r.read_pascal_text()?;
        instrument.flags = [r.read_u32()?, r.read_u32()?, r.read_u32()?];
        instrument.axis_label = r.read_pascal_text()?;
        Ok(instrument)
    }

    /// The (time, value) points of analog controller `controller`, one per scan, from its scan
    /// index. Fails on an index whose entries are not numbered 1, 2, 3, ...
    pub fn analog_points<R: Read + Seek>(
        &self,
        source: &mut R,
        controller: usize,
    ) -> Result<Vec<AnalogPoint>> {
        let mut r = BinaryReader::new(source);
        let (_, rh) = self.controller_run_header(&mut r, controller)?;
        let first = rh.sample_info.first_scan_number;
        let last = rh.sample_info.last_scan_number;
        if last < first {
            return Ok(Vec::new());
        }
        let n = u64::from(last - first) + 1;
        r.seek_to(rh.scan_index_addr)?;
        let mut entry = [0u8; ANALOG_INDEX_ENTRY];
        let entry = if self.version >= 64 {
            &mut entry[..]
        } else {
            &mut entry[..ANALOG_INDEX_ENTRY_V63]
        };
        r.check_count(n, entry.len() as u64)?;
        let mut points = Vec::with_capacity(n as usize);
        for k in 0..n {
            r.read_bytes_into(entry)?;
            let number = crate::bytes::read_u32_le(entry, 4)?;
            if u64::from(number) != k + 1 {
                return Err(Error::CorruptData(
                    "analog scan index entries are not numbered 1, 2, 3, ...",
                ));
            }
            points.push(AnalogPoint {
                time: crate::bytes::read_f64_le(entry, 32)?,
                value: crate::bytes::read_f64_le(entry, 56)?,
            });
        }
        Ok(points)
    }
}

/// One PDA scan index entry.
#[derive(Debug, Clone, Copy, PartialEq)]
#[non_exhaustive]
pub struct PdaScanInfo {
    /// Retention time in minutes.
    pub time: f64,
    /// Low and high end of the acquired wavelength range, in nm.
    pub low_wavelength: f64,
    /// High end of the acquired wavelength range, in nm.
    pub high_wavelength: f64,
    /// Sum of the scan's samples (ProteoWizard's total ion current of a PDA spectrum).
    pub total_absorbance: f64,
    /// Offset of the packet header from the controller's data address.
    pub packet_offset: u64,
}

/// One PDA spectrum.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub struct PdaSpectrum {
    /// Wavelengths in nm, from the first one, adding the step once per point.
    pub wavelengths: Vec<f64>,
    /// Detector counts, one per wavelength.
    pub intensities: Vec<f64>,
}

impl RawFileReader {
    /// The scan index of PDA controller `controller`.
    pub fn pda_index<R: Read + Seek>(
        &self,
        source: &mut R,
        controller: usize,
    ) -> Result<Vec<PdaScanInfo>> {
        if self.version < 64 {
            return Err(Error::UnsupportedLayout("PDA data below format 64"));
        }
        let mut r = BinaryReader::new(source);
        let (_, rh) = self.controller_run_header(&mut r, controller)?;
        let first = rh.sample_info.first_scan_number;
        let last = rh.sample_info.last_scan_number;
        if last < first {
            return Ok(Vec::new());
        }
        let n = u64::from(last - first) + 1;
        r.seek_to(rh.scan_index_addr)?;
        r.check_count(n, ANALOG_INDEX_ENTRY as u64)?;
        let mut out = Vec::with_capacity(n as usize);
        let mut entry = [0u8; ANALOG_INDEX_ENTRY];
        for k in 0..n {
            r.read_bytes_into(&mut entry)?;
            if u64::from(crate::bytes::read_u32_le(&entry, 4)?) != k + 1 {
                return Err(Error::CorruptData(
                    "PDA scan index entries are not numbered 1, 2, 3, ... in 72-byte steps",
                ));
            }
            out.push(PdaScanInfo {
                time: crate::bytes::read_f64_le(&entry, 32)?,
                low_wavelength: crate::bytes::read_f64_le(&entry, 40)?,
                high_wavelength: crate::bytes::read_f64_le(&entry, 48)?,
                total_absorbance: crate::bytes::read_f64_le(&entry, 56)?,
                packet_offset: crate::bytes::read_u64_le(&entry, 64)?,
            });
        }
        Ok(out)
    }

    /// The spectrum of one PDA scan, from its index entry (see [`RawFileReader::pda_index`]).
    /// Fails closed on a packet unlike the verified one: more than one segment, or the two
    /// `f64` after the first wavelength other than 0 and 1.
    pub fn pda_spectrum<R: Read + Seek>(
        &self,
        source: &mut R,
        controller: usize,
        info: &PdaScanInfo,
    ) -> Result<PdaSpectrum> {
        let mut r = BinaryReader::new(source);
        let (_, rh) = self.controller_run_header(&mut r, controller)?;
        let header_at = rh
            .data_addr
            .checked_add(info.packet_offset)
            .ok_or(Error::CorruptData("PDA packet offset overflows"))?;
        r.seek_to(header_at)?;
        let mut header = [0u8; 80];
        r.read_bytes_into(&mut header)?;
        let segments = crate::bytes::read_u32_le(&header, 0)?;
        let step = crate::bytes::read_f64_le(&header, 32)?;
        let start = crate::bytes::read_f64_le(&header, 40)?;
        let a = crate::bytes::read_f64_le(&header, 48)?;
        let b = crate::bytes::read_f64_le(&header, 56)?;
        let count = crate::bytes::read_u32_le(&header, 64)?;
        let samples_at = crate::bytes::read_u64_le(&header, 72)?;
        #[allow(clippy::float_cmp)] // exact 0 and 1, as written in the verified file
        let verified =
            segments == 1 && a == 0.0 && b == 1.0 && step.is_finite() && start.is_finite();
        if !verified {
            return Err(Error::UnsupportedLayout(
                "PDA packet header unlike the verified one (one segment, factors 0 and 1)",
            ));
        }
        r.seek_to(
            rh.data_addr
                .checked_add(samples_at)
                .ok_or(Error::CorruptData("PDA sample offset overflows"))?,
        )?;
        // MSV000096510's spectra have 476 samples; a crafted count is bounded by the file and
        // by this cap, since each sample becomes two f64 (wavelength and intensity)
        if count > MAX_PDA_SAMPLES {
            return Err(Error::AllocationTooLarge {
                offset: rh.data_addr.saturating_add(samples_at),
                requested: u64::from(count) * 4,
                available: u64::from(MAX_PDA_SAMPLES) * 4,
            });
        }
        r.check_count(u64::from(count), 4)?;
        let mut raw = vec![0u8; count as usize * 4];
        r.read_bytes_into(&mut raw)?;
        let intensities = raw
            .chunks_exact(4)
            .map(|c| f64::from(i32::from_le_bytes([c[0], c[1], c[2], c[3]])))
            .collect();
        // accumulated, not start + k * step: the oracle's last wavelength of MSV000096510 is
        // 399.08038736318053, the sum, where the product gives 399.0803873631861
        let mut wavelengths = Vec::with_capacity(count as usize);
        let mut w = start;
        for _ in 0..count {
            wavelengths.push(w);
            w += step;
        }
        Ok(PdaSpectrum {
            wavelengths,
            intensities,
        })
    }
}
