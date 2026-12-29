//! What `fuzz/` runs: the private decoders and row parsers. Compiled only with `--cfg fuzzing`,
//! which cargo-fuzz sets; no release has it.
use crate::tdf::{
    Frame, Limits, MetadataRow, MobilityModel, MzModel, compression, minitdf_blob, recalibration,
    schema, tsf_blob,
};

/// The frame decoders, LZF and Zstandard, whole and cut off.
pub fn decoder(data: &[u8]) {
    if data.len() < 5 || data.len() > 65_536 {
        return;
    }
    let scans = u16::from_le_bytes([data[1], data[2]]) as usize % 65;
    let peaks = u16::from_le_bytes([data[3], data[4]]) as usize % 2049;
    let limits = Limits {
        max_scans: 64,
        max_peaks: 2048,
        max_compressed_bytes: 65_536,
        max_decompressed_bytes: 32_768,
        ..Default::default()
    };
    // Twice into one frame and one decoded buffer, so a decode that follows a
    // partial or failed one fuzzes the buffer reuse in `decode_into` and in
    // `zstd_into` as well as the decoders.
    let mut frame = Frame::default();
    let mut decoded = Vec::new();
    for id in 1..=2 {
        let _ = compression::decode_into(
            1 + u32::from(data[0] & 1),
            id,
            &data[5..],
            scans,
            peaks,
            limits,
            &mut decoded,
            &mut frame,
        );
    }
    // The truncated-frame reader takes any prefix of an LZF frame.
    let _ = compression::decode_v1_prefix_into(3, &data[5..], scans, peaks, limits, &mut frame);
}

/// The TSF line spectrum and miniTDF spectrum blobs: the first two bytes are
/// the peak count the reader would have taken from its metadata, the rest is
/// the decompressed blob. Both parsers see every input, since either layout can
/// reach either parser only through a corrupt file.
pub fn spectrum_blobs(data: &[u8]) {
    if data.len() < 2 || data.len() > 32_768 {
        return;
    }
    let peaks = u16::from_le_bytes([data[0], data[1]]) as usize % 2049;
    let blob = &data[2..];
    // Twice through one pair of buffers, so a parse that follows a failed one
    // fuzzes the buffer reuse as well as the parsers.
    let mut indices = Vec::new();
    let mut intensities = Vec::new();
    for _ in 0..2 {
        if tsf_blob::line_spectrum_peaks(blob, peaks, &mut indices, &mut intensities).is_ok() {
            assert_eq!(indices.len(), peaks);
            assert_eq!(intensities.len(), peaks);
            assert!(indices.iter().all(|i| i.is_finite() && *i >= 0.0));
            assert!(intensities.iter().all(|i| i.is_finite() && *i >= 0.0));
        }
    }
    let mut samples = Vec::new();
    let mut counts = Vec::new();
    for _ in 0..2 {
        if tsf_blob::profile_spectrum_samples(blob, peaks, &mut samples, &mut counts).is_ok() {
            assert_eq!(blob.len(), peaks * 4);
            assert_eq!(samples.len(), counts.len());
            assert!(samples.windows(2).all(|w| w[0] < w[1]));
            assert!(samples.iter().all(|&s| (s as usize) < peaks));
            assert!(counts.iter().all(|&c| c != 0));
        }
    }
    let mut mz = Vec::new();
    for _ in 0..2 {
        if minitdf_blob::spectrum_peaks(blob, peaks, &mut mz, &mut intensities).is_ok() {
            assert_eq!(mz.len(), peaks);
            assert_eq!(intensities.len(), peaks);
            assert!(mz.iter().all(|mz| mz.is_finite() && *mz > 0.0));
            assert!(intensities.iter().all(|i| i.is_finite() && *i >= 0.0));
        }
    }
}

/// One row of any table: frames, and the calibration rows of the acquisition and of a
/// recalibration with their models.
pub fn schema_calibration(row: &MetadataRow) {
    if let Ok(frame) = schema::parse_frame(row) {
        let _ = schema::validate_frame(&frame, Limits::default(), 1_000_000);
    }
    let columns = schema::Columns {
        row,
        table: "MzCalibration",
    };
    if let Ok(calibration) = schema::mz_calibration(&columns)
        && let Ok(model) = MzModel::new(&calibration, 25.0, 26.0)
    {
        round_trip(&model);
    }
    let columns = schema::Columns {
        row,
        table: "TimsCalibration",
    };
    if let Ok(calibration) = schema::tims_calibration(&columns)
        && let Ok(model) = recalibration::mobility_model(&calibration)
    {
        scans(&model);
    }
    let columns = schema::Columns {
        row,
        table: "FrameMzCalibration",
    };
    if let Ok(model_type) = columns.i64("ModelType")
        && let Ok(model) =
            MzModel::of_frame(model_type, 0.2, 25_870.0, |name| columns.opt_f64(name))
    {
        round_trip(&model);
    }
}

/// The mobility model of any ten coefficients.
pub fn mobility(coefficients: [f64; 10]) {
    if let Ok(model) = MobilityModel::new(coefficients) {
        scans(&model);
    }
}

fn round_trip(model: &MzModel) {
    for tof in [0.0, 100_000.0, f64::from(u32::MAX)] {
        if let Ok(mz) = model.mz(tof) {
            let _ = model.tof_index(mz);
        }
    }
}

fn scans(model: &MobilityModel) {
    for scan in [0.0, 500.0, -1e10, 1e10] {
        let _ = model.one_over_k0(scan);
    }
}
