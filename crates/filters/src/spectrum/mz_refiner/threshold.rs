// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumList_MZRefiner.cpp
// (CVConditionalFilter, parseDoubleSet, operator<<) at ed8dc8a (Apache-2.0). See NOTICE.

//! The score threshold that selects identifications for the shift calculation.

use super::ident::{SpectrumIdentificationItem, pepxml_score_name_to_cvid};
use crate::error::{FilterError, Result};
use rawbridge_msdata::model::lexical::{format_g_msvc, lexical_cast_string};
use rawbridge_msdata::model::{CVID, CVID_Unknown, CVTranslator, LexicalCast, cv_term_info};

/// pwiz `CVConditionalFilter::CVConditionalFilterConfigData`.
#[derive(Clone, Debug)]
pub(crate) struct FilterConfig {
    pub software: CVID,
    pub cv_term: String,
    pub range_set: String,
    pub step: f64,
    pub max_steps: i32,
}

/// pwiz `CVConditionalFilter`.
#[derive(Clone, Debug)]
pub(crate) struct CvConditionalFilter {
    score_name: String,
    threshold: String,
    cvid: CVID,
    use_name: bool,
    max: f64,
    min: f64,
    step: f64,
    max_steps: f64,
    step_count: i32,
    is_and: bool,
    center: f64,
    is_min: bool,
    is_max: bool,
}

/// boost `lexical_cast<double>` failure text.
fn bad_cast() -> FilterError {
    FilterError::runtime("bad lexical cast: source type value could not be interpreted as target")
}

fn lexical_double(s: &str) -> Result<f64> {
    f64::lexical_cast(s).map_err(|_| bad_cast())
}

/// pwiz `parseDoubleSet`: `[min,max]`, `-x` (<= x), `x-` (>= x), `x-y`;
/// `--x` means <= -x. Returns (min, max).
pub(crate) fn parse_double_set(range_set: &str) -> Result<(f64, f64)> {
    let mut max_value = f64::MAX;
    let mut min_value = -max_value;
    let b = range_set.as_bytes();

    if b.first() == Some(&b'[') {
        // inner = rangeSet.substr(1, length - 2)
        let inner_end = range_set.len().saturating_sub(1).max(1);
        let inner = range_set.get(1..inner_end).unwrap_or("");
        let lower = match inner.rfind(',') {
            Some(p) => &inner[..p],
            None => inner,
        };
        if !lower.is_empty() {
            min_value = lexical_double(lower)?;
        }
        if let Some(p) = inner.rfind(',') {
            let upper = &inner[p + 1..];
            if !upper.is_empty() {
                max_value = lexical_double(upper)?;
            }
        }
    } else {
        let mut numbers: Vec<String> = Vec::new();
        let mut num_builder = String::new();
        const NUM_TESTER: &[u8] = b"1234567890.eE";
        let mut start_minus = false;
        let mut end_minus = false;
        let mut separated = false;
        for i in 0..b.len() {
            let c = b[i];
            if NUM_TESTER.contains(&c) {
                num_builder.push(c as char);
            } else if c == b'-' && i != 0 && b[i - 1] == b'e' {
                num_builder.push('-');
            } else if c == b'-' {
                if i == 0 {
                    start_minus = true;
                } else if i == 1 {
                    num_builder.push('-');
                } else if i == b.len() - 1 {
                    if !separated {
                        end_minus = true;
                        if start_minus {
                            start_minus = false;
                            num_builder = format!("-{num_builder}");
                        }
                    } else {
                        return Err(FilterError::user(
                            "[mzRefiner::parseRange] syntax error (start and end specified, with an infinite end also)",
                        ));
                    }
                } else if !separated {
                    separated = true;
                    if start_minus && !num_builder.starts_with('-') {
                        num_builder = format!("-{num_builder}");
                        start_minus = false;
                    }
                    numbers.push(std::mem::take(&mut num_builder));
                } else {
                    num_builder.push('-');
                }
            } else {
                return Err(FilterError::user(
                    "[mzRefiner::parseRange] invalid characters",
                ));
            }
        }
        numbers.push(num_builder);
        if (start_minus && end_minus) || ((start_minus || end_minus) && separated) {
            return Err(FilterError::user("[mzRefiner::parseRange] invalid syntax"));
        }
        let mut numbers2 = Vec::with_capacity(numbers.len());
        for n in &numbers {
            numbers2.push(lexical_double(n)?);
        }
        if start_minus {
            max_value = numbers2[0];
        } else if end_minus {
            min_value = numbers2[0];
        } else {
            min_value = numbers2[0];
            // pwiz reads numbers2[1] unchecked; a single number without '-' has no upper bound value
            max_value = *numbers2.get(1).ok_or_else(|| {
                FilterError::runtime(format!(
                    "[mzRefiner::parseRange] threshold \"{range_set}\" has no range separator (pwiz reads past the end of its number list)"
                ))
            })?;
        }
    }
    Ok((min_value, max_value))
}

impl CvConditionalFilter {
    /// pwiz `CVConditionalFilter(CVConditionalFilterConfigData)`.
    pub(crate) fn new(config: &FilterConfig) -> Result<Self> {
        let (min_value, max_value) = parse_double_set(&config.range_set)?;
        Ok(Self::with_values(
            config.software,
            &config.cv_term,
            max_value,
            min_value,
            true,
            true,
            config.step,
            config.max_steps,
        ))
    }

    /// pwiz `updateFilter(software, cvTerm, maxValue, minValue, useMax, useMin, step, maxStep)`.
    #[allow(clippy::too_many_arguments)]
    fn with_values(
        software: CVID,
        cv_term: &str,
        mut max_value: f64,
        mut min_value: f64,
        use_max: bool,
        use_min: bool,
        step: f64,
        max_step: i32,
    ) -> Self {
        let mut score_name = cv_term.to_string();
        let mut use_name = false;
        let mut cvid = pepxml_score_name_to_cvid(software, cv_term);
        if cvid == CVID_Unknown {
            cvid = CVTranslator::new().translate(cv_term);
            if cvid == CVID_Unknown {
                use_name = true;
            }
        }
        if !use_name {
            score_name = cv_term_info(cvid).name.to_string();
        }

        let threshold;
        let mut is_min = false;
        let mut is_max = false;
        if !use_max {
            max_value = f64::MAX;
            threshold = format!(">= {}", lexical_cast_string(&min_value));
            is_min = true;
        } else if !use_min {
            min_value = -max_value;
            threshold = format!("<= {}", lexical_cast_string(&max_value));
            is_max = true;
        } else {
            threshold = format!(
                "{} <= MME <= {}",
                lexical_cast_string(&min_value),
                lexical_cast_string(&max_value)
            );
        }
        CvConditionalFilter {
            score_name,
            threshold,
            cvid,
            use_name,
            max: max_value,
            min: min_value,
            step,
            max_steps: max_step as f64,
            step_count: 0,
            is_and: min_value < max_value,
            center: (min_value + max_value) / 2.0,
            is_min,
            is_max,
        }
    }

    pub(crate) fn score_name(&self) -> &str {
        &self.score_name
    }

    pub(crate) fn threshold(&self) -> &str {
        &self.threshold
    }

    /// pwiz `passesFilter`: Ok(Some(score)) if the item has the score and it
    /// passes, Ok(None) otherwise.
    pub(crate) fn passes_filter(&self, sii: &SpectrumIdentificationItem) -> Result<Option<f64>> {
        let mut found = false;
        let mut value = 0.0;
        if !self.use_name {
            let Some(p) = sii.cv_params.iter().find(|p| p.cvid == self.cvid) else {
                return Ok(None);
            };
            found = true;
            value = p.value_as::<f64>()?;
        } else {
            let lower = self.score_name.to_ascii_lowercase();
            for up in &sii.user_params {
                if up.name.to_ascii_lowercase().ends_with(&lower) {
                    found = true;
                    value = up.value_as::<f64>()?;
                    break;
                }
            }
            if !found {
                for cvp in &sii.cv_params {
                    if cvp.name().to_ascii_lowercase().ends_with(&lower) {
                        found = true;
                        value = cvp.value_as::<f64>()?;
                        break;
                    }
                }
            }
        }
        if found {
            let passes = if !self.is_and {
                (value <= self.max) || (value >= self.min)
            } else {
                (value <= self.max) && (value >= self.min)
            };
            return Ok(if passes { Some(value) } else { None });
        }
        Ok(None)
    }

    /// pwiz `isBetter(double, double)`.
    fn is_better_score(&self, l: f64, r: f64) -> bool {
        if !self.is_and && self.is_min {
            return l > r;
        }
        if !self.is_and && self.is_max {
            return l < r;
        }
        let left = (l - self.center).abs();
        let right = (r - self.center).abs();
        if self.is_and {
            left < right
        } else {
            left > right
        }
    }

    /// pwiz `isBetter(const ScanDataPtr&, const ScanDataPtr&)`: lower rank
    /// first (unless a rank is 0), then the better score.
    pub(crate) fn is_better(&self, l_rank: i32, l_score: f64, r_rank: i32, r_score: f64) -> bool {
        if l_rank != 0 && r_rank != 0 && l_rank != r_rank {
            return l_rank < r_rank;
        }
        self.is_better_score(l_score, r_score)
    }

    /// pwiz `adjustFilterByStep`: widens the threshold by `step`, printing the
    /// old and new filter to stdout. Returns false when no step is left.
    pub(crate) fn adjust_filter_by_step(&mut self) -> bool {
        let mut has_step = false;
        let mut oss = String::from("Adjusted filters: \n");
        oss.push_str(&format!("\tOld: {}\n", self.describe()));
        if self.step != 0.0 && (self.step_count as f64) < self.max_steps {
            has_step = true;
            if self.max.abs() != f64::MAX {
                self.max *= self.step;
            }
            if self.min.abs() != f64::MAX {
                self.min *= self.step;
            }
            self.step_count += 1;
        }
        if has_step {
            oss.push_str(&format!("\tNew: {}\n", self.describe()));
            println!("{oss}");
        }
        has_step
    }

    /// pwiz `operator<<(ostream&, CVConditionalFilter)`.
    fn describe(&self) -> String {
        format!(
            "{}; {} <= value {} value <= {}",
            self.score_name,
            format_g_msvc(self.min, 6),
            if self.is_and { "&&" } else { "||" },
            format_g_msvc(self.max, 6)
        )
    }
}
