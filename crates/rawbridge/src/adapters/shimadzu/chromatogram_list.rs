// Ported from ProteoWizard pwiz/data/vendor_readers/Shimadzu/ChromatogramList_Shimadzu.cpp and
// ChromatogramList_Shimadzu.hpp at ed8dc8a (Apache-2.0). See NOTICE.
//
// The vendor API calls of the original are mapped to `crate::adapters::shimadzu::lcd` (clean-room decoder).
// SRM transitions come from `rawbridge_shimadzu::SrmFile`.

//! Chromatogram list over a Shimadzu .lcd file.

use crate::adapters::shimadzu::RawFile;
use rawbridge_msdata::io::ReaderConfig;
use rawbridge_msdata::model::lexical::format_g_msvc;
use rawbridge_msdata::model::*;
use rawbridge_msdata::warning::{self, warn};
use rawbridge_shimadzu::Polarity;
use std::collections::HashMap;
use std::sync::Arc;

/// pwiz `ChromatogramList_Shimadzu::IndexEntry`.
#[derive(Clone, Debug)]
struct IndexEntry {
    identity: ChromatogramIdentity,
    chromatogram_type: CVID,
    /// Index into `SrmFile::transitions` for an SRM chromatogram.
    transition: usize,
}

/// pwiz `ChromatogramList_Shimadzu`.
pub struct ChromatogramListShimadzu {
    base: ChromatogramListBase,
    rawfile: Arc<RawFile>,
    global_chromatograms_are_ms1_only: bool,
    index: Vec<IndexEntry>,
    id_map: HashMap<String, usize>,
}

fn runtime(msg: impl Into<String>) -> Error {
    Error::runtime(msg.into())
}

impl ChromatogramListShimadzu {
    /// pwiz constructor plus `createIndex`.
    ///
    /// pwiz silently omits the TIC when the vendor library cannot give one ("some LabSolutions
    /// versions don't provide TIC"). Here a TIC that cannot be read, or whose smoothing was not
    /// verified, is left out with a warning.
    pub(crate) fn new(
        rawfile: Arc<RawFile>,
        config: &ReaderConfig,
    ) -> rawbridge_msdata::io::Result<Self> {
        let mut list = ChromatogramListShimadzu {
            base: ChromatogramListBase::default(),
            rawfile,
            global_chromatograms_are_ms1_only: config.global_chromatograms_are_ms1_only,
            index: Vec::new(),
            id_map: HashMap::new(),
        };
        list.create_index()?;
        Ok(list)
    }

    pub(crate) fn set_data_processing_ptr(&mut self, dp: DataProcessingPtr) {
        self.base.dp = Some(dp);
    }

    /// pwiz `createIndex`.
    fn create_index(&mut self) -> rawbridge_msdata::io::Result<()> {
        let qtof = match &*self.rawfile {
            RawFile::Qtof(f) => f,
            RawFile::Quad(_) => {
                // The vendor TIC of single-quadrupole data is a smoothed per-cycle sum whose
                // smoothing is not reproduced (docs/differences/reader-shimadzu.md).
                warn(
                    "[ChromatogramList_Shimadzu] TIC chromatogram not written: the vendor TIC of single-quadrupole data is not reproduced",
                );
                return Ok(());
            }
            // no TIC; the decoder's note says so
            RawFile::Scans(_) => return Ok(()),
            RawFile::Srm(f) => {
                let mut push = |id: String, chromatogram_type: CVID, transition: usize| {
                    let index = self.index.len();
                    self.id_map.insert(id.clone(), index);
                    self.index.push(IndexEntry {
                        identity: ChromatogramIdentity {
                            index,
                            id,
                            ..Default::default()
                        },
                        chromatogram_type,
                        transition,
                    });
                };
                // the TIC: per block, the sum of its intensities
                push("TIC".into(), MS_TIC_chromatogram, 0);
                for (i, t) in f.transitions().iter().enumerate() {
                    // pwiz polarityStringForFilter
                    let polarity = match t.polarity {
                        Polarity::Positive => "",
                        Polarity::Negative => "- ",
                    };
                    let id = format!(
                        "{polarity}SRM SIC Q1={} Q3={} Channel={} Event={} Segment={} CE={}",
                        format_g_msvc(t.q1, 10),
                        format_g_msvc(t.q3, 10),
                        t.channel,
                        t.event,
                        t.segment,
                        format_g_msvc(t.collision_energy, 10)
                    );
                    push(id, MS_SRM_chromatogram, i);
                }
                return Ok(());
            }
        };
        // The vendor TIC of a file with MS2 scans is not reproduced: it is not the smoothed
        // MS1 SumTIC (which holds whole-cycle sums there) and has points with no scan (13283
        // for 13073 scans on a DDA run). Leaving it out keeps the spectra readable; the
        // warning says so (docs/differences/reader-shimadzu.md).
        if qtof.ms_levels().iter().any(|&l| l > 1) {
            warn(
                "[ChromatogramList_Shimadzu] TIC chromatogram not written: the vendor TIC of a file with MS2 scans is not reproduced",
            );
            return Ok(());
        }
        // support file-level TIC for all file types
        let tic = qtof.tic(self.global_chromatograms_are_ms1_only);
        if self.global_chromatograms_are_ms1_only {
            // an option that was asked for is not ignored
            tic.map_err(crate::adapters::shimadzu::lcd::io_err)?;
        } else if warning::optional("[ChromatogramList_Shimadzu] TIC chromatogram", tic).is_none() {
            return Ok(());
        }
        let index = self.index.len();
        self.id_map.insert("TIC".into(), index);
        self.index.push(IndexEntry {
            identity: ChromatogramIdentity {
                index,
                id: "TIC".into(),
                ..Default::default()
            },
            chromatogram_type: MS_TIC_chromatogram,
            transition: 0,
        });
        // SRM transitions: none in Q-TOF data
        Ok(())
    }
}

impl ChromatogramList for ChromatogramListShimadzu {
    fn size(&self) -> usize {
        self.index.len()
    }

    fn chromatogram_identity(&self, index: usize) -> Result<&ChromatogramIdentity> {
        self.index.get(index).map(|e| &e.identity).ok_or_else(|| {
            runtime(format!(
                "[ChromatogramList_Shimadzu::chromatogramIdentity()] Bad index: {index}"
            ))
        })
    }

    fn find(&self, id: &str) -> usize {
        self.id_map.get(id).copied().unwrap_or(self.index.len())
    }

    fn chromatogram(&self, index: usize, get_binary_data: bool) -> Result<ChromatogramPtr> {
        self.chromatogram_with_detail(
            index,
            if get_binary_data {
                DetailLevel::FullData
            } else {
                DetailLevel::FullMetadata
            },
        )
    }

    fn chromatogram_with_detail(
        &self,
        index: usize,
        detail_level: DetailLevel,
    ) -> Result<ChromatogramPtr> {
        let ci = self.index.get(index).ok_or_else(|| {
            runtime(format!(
                "[ChromatogramList_Shimadzu::chromatogram()] Bad index: {index}"
            ))
        })?;
        let mut result = Chromatogram::default();
        result.identity.index = ci.identity.index;
        result.identity.id = ci.identity.id.clone();
        result.set_cv(ci.chromatogram_type);

        let get_binary_data = detail_level == DetailLevel::FullData;

        if let RawFile::Srm(f) = &*self.rawfile {
            if ci.chromatogram_type == MS_SRM_chromatogram {
                let t = &f.transitions()[ci.transition];
                result
                    .precursor
                    .isolation_window
                    .set(MS_isolation_window_target_m_z, t.q1, MS_m_z);
                result.precursor.activation.set_cv(MS_CID);
                result.precursor.activation.set(
                    MS_collision_energy,
                    t.collision_energy,
                    UO_electronvolt,
                );
                result.set_cv(match t.polarity {
                    Polarity::Positive => MS_positive_scan,
                    Polarity::Negative => MS_negative_scan,
                });
                result
                    .product
                    .isolation_window
                    .set(MS_isolation_window_target_m_z, t.q3, MS_m_z);
            }
            if detail_level < DetailLevel::FullMetadata {
                return Ok(Arc::new(result));
            }
            if self.global_chromatograms_are_ms1_only {
                return Err(runtime(
                    "[ChromatogramList_Shimadzu] globalChromatogramsAreMs1Only on SRM data is not verified",
                ));
            }
            let (times, values) = if ci.chromatogram_type == MS_TIC_chromatogram {
                f.smoothed_tic()
            } else {
                f.smoothed_chromatogram(ci.transition)
                    .ok_or_else(|| runtime("[ChromatogramList_Shimadzu] bad transition"))?
            };
            if get_binary_data {
                result.set_time_intensity_arrays(
                    times,
                    values,
                    UO_second,
                    MS_number_of_detector_counts,
                )?;
            }
            result.default_array_length = times.len();
            return Ok(Arc::new(result));
        }
        if ci.chromatogram_type == MS_TIC_chromatogram {
            if detail_level < DetailLevel::FullMetadata {
                return Ok(Arc::new(result));
            }
            let RawFile::Qtof(qtof) = &*self.rawfile else {
                return Err(runtime(
                    "[ChromatogramList_Shimadzu] no TIC for this data kind",
                ));
            };
            let (t, v) = qtof
                .tic(self.global_chromatograms_are_ms1_only)
                .map_err(|e| runtime(e.to_string()))?;
            if get_binary_data {
                result.set_time_intensity_arrays(
                    &t,
                    &v,
                    UO_second,
                    MS_number_of_detector_counts,
                )?;
            }
            result.default_array_length = t.len();
        }
        Ok(Arc::new(result))
    }

    fn data_processing_ptr(&self) -> Option<DataProcessingPtr> {
        self.base.data_processing_ptr()
    }
}
