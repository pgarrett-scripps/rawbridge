//! ddaPASEF MS2 merged per precursor.
//!
//! A ddaPASEF precursor is isolated in one or more frames. Its spectrum here is the sum of all of
//! them, in TOF indices and stored counts: the points of equal TOF index are summed, each sum is
//! smoothed over its neighbours and local maxima are kept. The method is that of timsrust 0.6.6 and
//! Sage Plus; the mobility of the peaks is kept in addition.

use crate::tdf::{
    AcquisitionType, Error, ErrorKind, Frame, MobilityModel, PasefFrameMsMsInfo, Polarity,
    Precursor, Result, TdfReader, invalid,
};
use std::{
    borrow::Borrow,
    collections::{HashMap, VecDeque},
    ops::Range,
    sync::{Arc, Mutex, PoisonError},
};

/// How the points of a precursor's frames become peaks. Windows are in TOF indices.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default, deny_unknown_fields))]
#[non_exhaustive]
pub struct PrecursorMerging {
    /// Add to every point the counts of the points up to this many TOF indices away. 0 does not
    /// smooth. Default 1.
    pub smoothing_window: u32,
    /// Of two points up to this many TOF indices apart keep the more intense one, the first one of
    /// equals. 0 keeps every point. Default 1.
    pub centroiding_window: u32,
    /// Give every peak its 1/K0. Default true: a mobility calibration that is not supported is then
    /// an error. False does not read the calibration, for a caller that has no use for the values.
    pub ion_mobility: bool,
}

impl Default for PrecursorMerging {
    fn default() -> Self {
        Self {
            smoothing_window: 1,
            centroiding_window: 1,
            ion_mobility: true,
        }
    }
}

/// The merged MS2 spectrum of one precursor.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
pub struct PrecursorSpectrum {
    /// Its row of `Precursors`. The m/z values are those recorded; see
    /// [`TdfReader::recalibrated_mz`].
    pub precursor: Precursor,
    /// Retention time of its survey frame (`Precursors.Parent`), in seconds. `None` when the file
    /// names none or lacks it.
    pub rt: Option<f64>,
    /// Polarity of its MS2 frames.
    pub polarity: Polarity,
    /// 1/K0 of its apex (`Precursors.ScanNumber`) in V·s/cm², with the calibration of its last frame.
    /// `None` when the file has no apex, and without [`PrecursorMerging::ion_mobility`].
    pub precursor_one_over_k0: Option<f64>,
    /// Its isolations, in table order: scans, isolation window and collision energy.
    pub windows: Vec<PasefFrameMsMsInfo>,
    /// The frame of each isolation, without the frames that have no peaks.
    pub frames: Vec<u64>,
    /// TOF index of every peak, ascending.
    pub tof_indices: Vec<u32>,
    /// Summed stored counts of every peak, not normalized to an accumulation time.
    pub intensities: Vec<u64>,
    /// 1/K0 of every peak in V·s/cm²: the mean over the points summed into it (by smoothing too),
    /// weighted by their intensities, each with the calibration of its frame. `None` without
    /// [`PrecursorMerging::ion_mobility`].
    pub one_over_k0: Option<Vec<f64>>,
}

/// Decoded frames kept for the next precursors. Precursors of one survey frame share their frames.
const CACHED_FRAMES: usize = 64;

/// The merged MS2 spectra of a ddaPASEF run, in the order of `Precursors.Id`. Each is read when
/// asked for; several threads can read at once.
///
/// `R` is a reference to the reader, or an owner of it.
pub struct PrecursorSpectra<R> {
    reader: R,
    merging: PrecursorMerging,
    /// `PasefFrameMsMsInfo` rows with a precursor, by precursor and then in table order.
    windows: Vec<PasefFrameMsMsInfo>,
    /// Precursor id and its part of `windows`.
    groups: Vec<(u64, Range<usize>)>,
    precursors: HashMap<u64, Precursor>,
    cache: Mutex<VecDeque<Arc<Frame>>>,
}

impl TdfReader {
    /// The MS2 spectra of a ddaPASEF run, merged per precursor. An error for other acquisitions.
    pub fn precursor_spectra(&self, merging: PrecursorMerging) -> Result<PrecursorSpectra<&Self>> {
        PrecursorSpectra::new(self, merging)
    }
}

impl<R: Borrow<TdfReader>> PrecursorSpectra<R> {
    /// As [`TdfReader::precursor_spectra`], for a caller that hands over an owner of the reader.
    pub fn new(reader: R, merging: PrecursorMerging) -> Result<Self> {
        let tdf = reader.borrow();
        if tdf.acquisition_type() != AcquisitionType::DdaPasef {
            return Err(Error::Unsupported(
                "MS2 merged per precursor is for ddaPASEF acquisitions".into(),
            ));
        }
        let mut windows = tdf.pasef_frame_msms_info()?;
        windows.retain(|row| row.precursor.is_some());
        windows.sort_by_key(|row| row.precursor); // stable: table order within a precursor
        let mut groups: Vec<(u64, Range<usize>)> = Vec::new();
        for (at, id) in windows.iter().filter_map(|row| row.precursor).enumerate() {
            match groups.last_mut() {
                Some((last, range)) if *last == id => range.end = at + 1,
                _ => groups.push((id, at..at + 1)),
            }
        }
        let precursors = tdf.precursors()?.into_iter().map(|p| (p.id, p)).collect();
        Ok(Self {
            reader,
            merging,
            windows,
            groups,
            precursors,
            cache: Mutex::default(),
        })
    }

    /// Number of precursors with at least one isolation.
    pub fn len(&self) -> usize {
        self.groups.len()
    }

    /// True when no precursor was isolated.
    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    /// `Precursors.Id` of the spectrum at `index`.
    pub fn precursor_id(&self, index: usize) -> Option<u64> {
        self.groups.get(index).map(|(id, _)| *id)
    }

    /// Index of the spectrum of the precursor with this `Precursors.Id`; `None` when it was not
    /// isolated.
    pub fn find(&self, precursor_id: u64) -> Option<usize> {
        self.groups
            .binary_search_by_key(&precursor_id, |(id, _)| *id)
            .ok()
    }

    /// The `Precursors` row of the spectrum at `index`; `None` when the table lacks it.
    pub fn precursor(&self, index: usize) -> Option<&Precursor> {
        self.precursors.get(&self.precursor_id(index)?)
    }

    /// The isolations of the spectrum at `index`, in table order.
    pub fn windows(&self, index: usize) -> &[PasefFrameMsMsInfo] {
        self.groups
            .get(index)
            .map_or(&[], |(_, range)| &self.windows[range.clone()])
    }

    /// Read and merge the spectrum at `index`. An error if one of its frames cannot be read: a
    /// part of the frames is never returned as the spectrum.
    pub fn get(&self, index: usize) -> Result<PrecursorSpectrum> {
        self.get_scaled(index, |_, count| u64::from(count))
    }

    /// [`Self::get`] with `scale(frame, count)` summed in place of every stored count.
    #[doc(hidden)]
    pub fn get_scaled(
        &self,
        index: usize,
        mut scale: impl FnMut(u64, u32) -> u64,
    ) -> Result<PrecursorSpectrum> {
        let (id, _) = self.groups.get(index).ok_or_else(|| {
            invalid(format!(
                "precursor spectrum {index} of {}",
                self.groups.len()
            ))
        })?;
        let precursor = self
            .precursors
            .get(id)
            .ok_or_else(|| invalid(format!("precursor {id} is not in Precursors")))?;
        let windows = self.windows(index);
        let mut frames = Vec::with_capacity(windows.len());
        let mut points = Vec::new();
        for window in windows {
            let frame = self.frame(window.frame)?;
            if frame.intensities.is_empty() {
                continue;
            }
            frames.push(window.frame);
            let model = match self.merging.ion_mobility {
                true => Some(self.mobility_model(window.frame)?),
                false => None,
            };
            add_points(&frame, window, model.as_ref(), &mut scale, &mut points)?;
        }
        let peaks = merge(points, self.merging);
        let info = |id| self.reader.borrow().frame(id);
        let last = frames.last().copied().or(windows.last().map(|w| w.frame));
        let precursor_one_over_k0 = match (precursor.scan_number, last) {
            (Some(scan), Some(frame)) if self.merging.ion_mobility => {
                Some(self.mobility_model(frame)?.one_over_k0(scan)?).filter(|k0| *k0 > 0.0)
            }
            _ => None,
        };
        Ok(PrecursorSpectrum {
            precursor: precursor.clone(),
            rt: precursor
                .parent
                .and_then(info)
                .map(|frame| frame.retention_time_seconds),
            polarity: last.and_then(info).map(|f| f.polarity).unwrap_or_default(),
            precursor_one_over_k0,
            windows: windows.to_vec(),
            frames,
            tof_indices: peaks.iter().map(|p| p.tof).collect(),
            intensities: peaks.iter().map(|p| p.intensity).collect(),
            one_over_k0: self
                .merging
                .ion_mobility
                .then(|| peaks.iter().map(Point::mean_k0).collect()),
        })
    }

    /// Calibrated m/z of the peaks of `spectrum`: the mean of the values its frames give the TOF
    /// index. The frames of a precursor differ by far less than one TOF index.
    pub fn mz(&self, spectrum: &PrecursorSpectrum) -> Result<Vec<f64>> {
        let models = spectrum
            .frames
            .iter()
            .map(|&id| self.reader.borrow().mz_model(id))
            .collect::<Result<Vec<_>>>()?;
        let mean = |&tof: &u32| {
            let mut sum = 0.0;
            for model in &models {
                sum += model.mz(f64::from(tof))?;
            }
            Ok(sum / models.len() as f64)
        };
        spectrum.tof_indices.iter().map(mean).collect()
    }

    fn mobility_model(&self, frame: u64) -> Result<MobilityModel> {
        let model = self.reader.borrow().mobility_model(frame);
        model.map_err(|error| match error.kind() {
            ErrorKind::Unsupported => Error::Unsupported(format!(
                "{error}; PrecursorMerging::ion_mobility = false reads the spectra without 1/K0"
            )),
            _ => error,
        })
    }

    fn frame(&self, id: u64) -> Result<Arc<Frame>> {
        let cache = || self.cache.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(frame) = cache().iter().find(|frame| frame.id == id) {
            return Ok(frame.clone());
        }
        let frame = Arc::new(self.reader.borrow().read_frame(id)?);
        let mut cache = cache();
        if cache.len() == CACHED_FRAMES {
            cache.pop_front();
        }
        cache.push_back(frame.clone());
        Ok(frame)
    }
}

/// One point, or the sum of several.
#[derive(Clone, Copy, Debug)]
struct Point {
    tof: u32,
    intensity: u64,
    /// Sum of 1/K0 times intensity.
    weighted_k0: f64,
    /// Number of points and the sum of their 1/K0, for a peak without intensity.
    points: u32,
    k0: f64,
}

impl Point {
    fn add(&mut self, other: &Point) {
        self.intensity += other.intensity;
        self.weighted_k0 += other.weighted_k0;
        self.points += other.points;
        self.k0 += other.k0;
    }

    fn mean_k0(&self) -> f64 {
        if self.intensity > 0 {
            self.weighted_k0 / self.intensity as f64
        } else {
            self.k0 / f64::from(self.points)
        }
    }
}

/// Append the points of `frame` that `window` isolated.
fn add_points(
    frame: &Frame,
    window: &PasefFrameMsMsInfo,
    model: Option<&MobilityModel>,
    scale: &mut impl FnMut(u64, u32) -> u64,
    points: &mut Vec<Point>,
) -> Result<()> {
    let (begin, end) = (window.scan_num_begin as usize, window.scan_num_end as usize);
    let offsets = frame.scan_offsets.get(begin..=end).ok_or_else(|| {
        invalid(format!(
            "frame {} has {} scans, scans {begin}..{end} were isolated",
            frame.id,
            frame.scan_count()
        ))
    })?;
    for (scan, range) in (begin..end).zip(offsets.windows(2)) {
        let range = range[0]..range[1];
        if range.is_empty() {
            continue;
        }
        let k0 = match model {
            Some(model) => model.one_over_k0(scan as f64)?,
            None => 0.0, // not returned
        };
        let tofs = &frame.tof_indices[range.clone()];
        for (&tof, &count) in tofs.iter().zip(&frame.intensities[range]) {
            let intensity = scale(frame.id, count);
            points.push(Point {
                tof,
                intensity,
                weighted_k0: k0 * intensity as f64,
                points: 1,
                k0,
            });
        }
    }
    Ok(())
}

fn merge(mut points: Vec<Point>, merging: PrecursorMerging) -> Vec<Point> {
    points.sort_by_key(|point| point.tof);
    points.dedup_by(|next, sum| {
        let equal = next.tof == sum.tof;
        if equal {
            sum.add(next);
        }
        equal
    });
    centroid(
        smooth(points, merging.smoothing_window),
        merging.centroiding_window,
    )
}

/// The later points up to `window` TOF indices from `points[at]`, as positions.
fn neighbours(points: &[Point], at: usize, window: u32) -> Range<usize> {
    let near = |next: &&Point| next.tof - points[at].tof <= window;
    at + 1..at + 1 + points[at + 1..].iter().take_while(near).count()
}

/// Add to every point its neighbours, as they were before smoothing.
fn smooth(points: Vec<Point>, window: u32) -> Vec<Point> {
    if window == 0 {
        return points;
    }
    let mut smoothed = points.clone();
    for at in 0..points.len() {
        for next in neighbours(&points, at, window) {
            smoothed[at].add(&points[next]);
            smoothed[next].add(&points[at]);
        }
    }
    smoothed
}

/// Of two neighbours drop the less intense one, the later one of equals. A dropped point still
/// drops others.
fn centroid(points: Vec<Point>, window: u32) -> Vec<Point> {
    if window == 0 {
        return points;
    }
    let mut keep = vec![true; points.len()];
    for at in 0..points.len() {
        for next in neighbours(&points, at, window) {
            let less = points[at].intensity < points[next].intensity;
            keep[if less { at } else { next }] = false;
        }
    }
    let kept = points.into_iter().zip(keep);
    kept.filter_map(|(point, keep)| keep.then_some(point))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn merged(
        points: &[(u32, u64, f64)],
        smoothing: u32,
        centroiding: u32,
    ) -> Vec<(u32, u64, f64)> {
        let points = points
            .iter()
            .map(|&(tof, intensity, k0)| Point {
                tof,
                intensity,
                weighted_k0: k0 * intensity as f64,
                points: 1,
                k0,
            })
            .collect();
        let merging = PrecursorMerging {
            smoothing_window: smoothing,
            centroiding_window: centroiding,
            ..Default::default()
        };
        merge(points, merging)
            .iter()
            .map(|p| (p.tof, p.intensity, p.mean_k0()))
            .collect()
    }

    #[test]
    fn equal_tof_indices_are_summed() {
        let points = [(7, 10, 1.0), (3, 5, 0.8), (7, 30, 1.2)];
        assert_eq!(merged(&points, 0, 0), [(3, 5, 0.8), (7, 40, 1.15)]);
        assert_eq!(merged(&[], 1, 1), []);
        // points without intensity do not move the mobility of others, and have one of their own
        let zeros = [(3, 0, 0.8), (3, 0, 1.0), (7, 0, 1.0), (7, 30, 1.2)];
        assert_eq!(merged(&zeros, 0, 0), [(3, 0, 0.9), (7, 30, 1.2)]);
    }

    #[test]
    fn smoothing_adds_the_unsmoothed_neighbours() {
        let points = [(10, 1, 1.0), (11, 2, 1.0), (12, 4, 1.0), (14, 8, 1.0)];
        let smoothed = [(10, 3, 1.0), (11, 7, 1.0), (12, 6, 1.0), (14, 8, 1.0)];
        assert_eq!(merged(&points, 1, 0), smoothed);
        // the neighbours' mobility comes with their counts
        assert_eq!(
            merged(&[(1, 1, 1.0), (2, 3, 2.0)], 1, 0),
            [(1, 4, 1.75), (2, 4, 1.75)]
        );
    }

    #[test]
    fn centroiding_keeps_local_maxima_and_the_first_of_equals() {
        let points = [
            (1, 5, 1.0),
            (2, 5, 1.0),
            (3, 9, 1.0),
            (4, 2, 1.0),
            (6, 1, 1.0),
        ];
        // 2 drops out against 1 and 3; 1 stays, 6 has no neighbour
        assert_eq!(
            merged(&points, 0, 1),
            [(1, 5, 1.0), (3, 9, 1.0), (6, 1, 1.0)]
        );
        assert_eq!(merged(&points, 0, 2), [(3, 9, 1.0)]);
    }
}
