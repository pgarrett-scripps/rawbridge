// Ported from ProteoWizard pwiz/analysis/spectrum_processing/SpectrumListFactory.cpp and
// pwiz/analysis/chromatogram_processing/ChromatogramListFactory.cpp (wrap, usage) and
// pwiz/utility/misc/IterationListener.hpp at ed8dc8a (Apache-2.0). See NOTICE.

//! `--filter` and `--chromatogramFilter` dispatch.
//! pwiz: `SpectrumListFactory`, `ChromatogramListFactory`.

use crate::error::{FilterError, Result};
use crate::istream::is_space;
use crate::registry::{CHROMATOGRAM_FILTERS, SPECTRUM_FILTERS};
use rawbridge_msdata::model::{ChromatogramListPtr, MSData, SpectrumListPtr};
use std::sync::Arc;

/// Answer of an [`IterationListener`]. pwiz: `IterationListener::Status`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IterationStatus {
    /// pwiz `Status_Ok`.
    Ok,
    /// pwiz `Status_Cancel`: stop the iteration.
    Cancel,
}

/// Progress listener for long filter work (pwiz `IterationListenerRegistry`,
/// which filters receive as `ilr`). Called with (index, count, message), e.g.
/// `"filtering spectra (by set of MS levels)"`.
pub trait IterationListener: Send + Sync {
    /// pwiz `broadcastUpdateMessage(UpdateMessage(index, count, message))`.
    fn update(&self, index: usize, count: usize, message: &str) -> IterationStatus;
}

/// Everything a filter constructor gets besides its inner list and argument.
/// pwiz: the `(const MSData& msd, ..., IterationListenerRegistry* ilr)` parameters.
#[derive(Clone)]
pub struct FilterContext<'a> {
    /// The document being converted (pwiz `msd`).
    pub msd: &'a MSData,
    /// Progress listener (pwiz `ilr`; `None` = null pointer).
    pub progress: Option<Arc<dyn IterationListener>>,
    /// `peakPicking` keeps the ion mobility of the peaks it picks, or warns that it cannot. pwiz
    /// drops it without notice, so this is false for a conversion and set by the library only.
    pub keep_ion_mobility: bool,
    /// `peakPicking` takes a mass spectrum whose file states no MS level, or 0, as MS level 1, the
    /// level the library gives it. pwiz leaves such a spectrum unpicked, so this is false for a
    /// conversion and set by the library only.
    pub unstated_ms_level_is_1: bool,
}

impl<'a> FilterContext<'a> {
    /// Context without a progress listener.
    pub fn new(msd: &'a MSData) -> Self {
        FilterContext {
            msd,
            progress: None,
            keep_ion_mobility: false,
            unstated_ms_level_is_1: false,
        }
    }

    /// Context with an optional progress listener.
    pub fn with_progress(msd: &'a MSData, progress: Option<Arc<dyn IterationListener>>) -> Self {
        FilterContext {
            progress,
            ..Self::new(msd)
        }
    }

    /// The listener as a borrowed trait object (pwiz passes `ilr` on).
    pub fn progress(&self) -> Option<&dyn IterationListener> {
        self.progress.as_deref()
    }
}

/// Builds a spectrum filter: `(context, inner list, argument text)`.
/// The argument is everything after the filter name, including the leading
/// space. pwiz: `FilterCreator` (`msd.run.spectrumListPtr` is passed as `inner`).
pub type SpectrumFilterCreator =
    fn(&FilterContext, SpectrumListPtr, &str) -> Result<SpectrumListPtr>;

/// Builds a chromatogram filter. pwiz: ChromatogramListFactory `FilterCreator`.
pub type ChromatogramFilterCreator =
    fn(&FilterContext, ChromatogramListPtr, &str) -> Result<ChromatogramListPtr>;

/// A filter's name and help text. pwiz: `command` and `UsageInfo`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FilterInfo {
    /// Filter name, matched case-sensitively (pwiz `command`).
    pub name: &'static str,
    /// Argument synopsis, exactly as pwiz (`usage[0]`).
    pub usage: &'static str,
    /// Detailed help, exactly as pwiz (`usage[1]`).
    pub details: &'static str,
}

/// One `--filter` entry. pwiz: `JumpTableEntry`.
#[derive(Clone, Copy)]
pub struct SpectrumFilterEntry {
    /// Name and help text.
    pub info: FilterInfo,
    /// Constructor (pwiz `filterCreator_*`).
    pub create: SpectrumFilterCreator,
}

/// One `--chromatogramFilter` entry.
#[derive(Clone, Copy)]
pub struct ChromatogramFilterEntry {
    /// Name and help text.
    pub info: FilterInfo,
    /// Constructor.
    pub create: ChromatogramFilterCreator,
}

/// Ported spectrum filters in pwiz jump-table (help) order.
pub fn spectrum_filters() -> impl Iterator<Item = &'static SpectrumFilterEntry> + Clone {
    SPECTRUM_FILTERS.iter().flatten()
}

/// Ported chromatogram filters in pwiz jump-table order.
pub fn chromatogram_filters() -> impl Iterator<Item = &'static ChromatogramFilterEntry> + Clone {
    CHROMATOGRAM_FILTERS.iter().flatten()
}

/// Splits `wrapper` into (command, arg) like pwiz: `iss >> command` (first
/// whitespace-delimited token) and `arg = wrapper.substr(command.size())`.
fn split_command(wrapper: &str) -> (String, String) {
    let command: String = wrapper
        .trim_start_matches(|c: char| c.is_ascii() && is_space(c as u8))
        .split(|c: char| c.is_ascii() && is_space(c as u8))
        .next()
        .unwrap_or("")
        .to_string();
    let arg = String::from_utf8_lossy(&wrapper.as_bytes()[command.len().min(wrapper.len())..])
        .into_owned();
    (command, arg)
}

/// Resolves the entry for `wrapper`, retrying with one layer of quotes removed
/// (a quoted command line copied into a config file, e.g. `filter="index [3,7]"`).
/// Returns the entry and the argument text.
fn lookup<E: 'static>(
    entries: impl Iterator<Item = &'static E> + Clone,
    name_of: fn(&E) -> &str,
    wrapper: &str,
) -> Option<(&'static E, String)> {
    let (mut command, mut arg) = split_command(wrapper);
    if let Some(e) = entries.clone().find(|e| name_of(e) == command) {
        return Some((e, arg));
    }
    let quot = if command.starts_with('"') {
        "\""
    } else if command.starts_with('\'') {
        "'"
    } else {
        ""
    };
    if quot.is_empty() {
        return None;
    }
    command.remove(0);
    if !arg.is_empty() {
        if arg.ends_with(quot) {
            arg.pop();
        }
    } else if command.ends_with(quot) {
        command.pop();
    }
    entries
        .into_iter()
        .find(|e| name_of(e) == command)
        .map(|e| (e, arg))
}

/// Applies one `--filter` to `list`. Like pwiz's `wrap` but without touching
/// an `MSData`: the caller replaces its list and calls `msd.filter_applied()`
/// (use [`wrap`] to do both). Unknown filter: `User("[SpectrumListFactory] Unknown wrapper: ...")`.
pub fn wrap_list(
    list: SpectrumListPtr,
    wrapper: &str,
    ctx: &FilterContext,
) -> Result<SpectrumListPtr> {
    let Some((entry, arg)) = lookup(spectrum_filters(), |e| e.info.name, wrapper) else {
        return Err(FilterError::user(format!(
            "[SpectrumListFactory] Unknown wrapper: {wrapper}"
        )));
    };
    (entry.create)(ctx, list, &arg)
}

/// [`wrap_with`] without a progress listener.
pub fn wrap(msd: &mut MSData, wrapper: &str) -> Result<()> {
    wrap_with(msd, wrapper, None)
}

/// Wraps `msd.run.spectrum_list_ptr` with one filter and counts it
/// (`msd.filter_applied()`). No-op without a spectrum list.
/// pwiz: `SpectrumListFactory::wrap(MSData&, const string&, ilr)`.
pub fn wrap_with(
    msd: &mut MSData,
    wrapper: &str,
    progress: Option<Arc<dyn IterationListener>>,
) -> Result<()> {
    let Some(list) = msd.run.spectrum_list_ptr.clone() else {
        return Ok(());
    };
    let filtered = wrap_list(list, wrapper, &FilterContext::with_progress(msd, progress))?;
    msd.filter_applied(); // increase the filter count
    msd.run.spectrum_list_ptr = Some(filtered);
    Ok(())
}

/// [`wrap_all_with`] without a progress listener.
pub fn wrap_all(msd: &mut MSData, wrappers: &[impl AsRef<str>]) -> Result<()> {
    wrap_all_with(msd, wrappers, None)
}

/// Applies every filter in order, collecting errors like pwiz: all filters are
/// attempted; if any non-user error occurred the result is
/// `Runtime(other errors + user errors)`, else `User(user errors)`; each
/// message is followed by `\n`.
/// pwiz: `SpectrumListFactory::wrap(MSData&, const vector<string>&, ilr)`.
pub fn wrap_all_with(
    msd: &mut MSData,
    wrappers: &[impl AsRef<str>],
    progress: Option<Arc<dyn IterationListener>>,
) -> Result<()> {
    let mut user_errors = String::new();
    let mut other_errors = String::new();
    for w in wrappers {
        match wrap_with(msd, w.as_ref(), progress.clone()) {
            Ok(()) => {}
            Err(FilterError::User(m)) => {
                user_errors.push_str(&m);
                user_errors.push('\n');
            }
            Err(FilterError::Runtime(m)) => {
                other_errors.push_str(&m);
                other_errors.push('\n');
            }
        }
    }
    if !other_errors.is_empty() {
        return Err(FilterError::Runtime(other_errors + &user_errors));
    }
    if !user_errors.is_empty() {
        return Err(FilterError::User(user_errors));
    }
    Ok(())
}

/// Applies one `--chromatogramFilter` to `list`; `Ok(None)` for an unknown
/// name (pwiz prints `[ChromatogramListFactory] Ignoring wrapper: ...` to
/// stderr and continues).
pub fn wrap_chromatogram_list(
    list: ChromatogramListPtr,
    wrapper: &str,
    ctx: &FilterContext,
) -> Result<Option<ChromatogramListPtr>> {
    let Some((entry, arg)) = lookup(chromatogram_filters(), |e| e.info.name, wrapper) else {
        eprintln!("[ChromatogramListFactory] Ignoring wrapper: {wrapper}");
        return Ok(None);
    };
    (entry.create)(ctx, list, &arg).map(Some)
}

/// [`wrap_chromatogram_with`] without a progress listener.
pub fn wrap_chromatogram(msd: &mut MSData, wrapper: &str) -> Result<()> {
    wrap_chromatogram_with(msd, wrapper, None)
}

/// pwiz `ChromatogramListFactory::wrap(MSData&, const string&, ilr)`.
pub fn wrap_chromatogram_with(
    msd: &mut MSData,
    wrapper: &str,
    progress: Option<Arc<dyn IterationListener>>,
) -> Result<()> {
    let Some(list) = msd.run.chromatogram_list_ptr.clone() else {
        return Ok(());
    };
    let ctx = FilterContext::with_progress(msd, progress);
    if let Some(filtered) = wrap_chromatogram_list(list, wrapper, &ctx)? {
        msd.filter_applied();
        msd.run.chromatogram_list_ptr = Some(filtered);
    }
    Ok(())
}

/// [`wrap_chromatogram_all_with`] without a progress listener.
pub fn wrap_chromatogram_all(msd: &mut MSData, wrappers: &[impl AsRef<str>]) -> Result<()> {
    wrap_chromatogram_all_with(msd, wrappers, None)
}

/// pwiz `ChromatogramListFactory::wrap(MSData&, const vector<string>&, ilr)`:
/// applied in order, the first error propagates (no aggregation).
pub fn wrap_chromatogram_all_with(
    msd: &mut MSData,
    wrappers: &[impl AsRef<str>],
    progress: Option<Arc<dyn IterationListener>>,
) -> Result<()> {
    for w in wrappers {
        wrap_chromatogram_with(msd, w.as_ref(), progress.clone())?;
    }
    Ok(())
}

const INT_SET_HELP: &str = "Many filters take 'int_set' arguments.  An 'int_set' is a list of intervals of the form [a,b] or a[-][b].\n\
For example '[0,3]' and '0-3' both mean 'the set of integers from 0 to 3 inclusive'.\n\
'1-' means 'the set of integers from 1 to the largest allowable number'.  \n\
'9' is also an integer set, equivalent to '[9,9]'.\n\
'[0,2] 5-7' is the set '0 1 2 5 6 7'. \n\n";

/// pwiz's "tidy up the word wrap" pass of `usage()`.
fn word_wrap(s: String, max_line_length: usize) -> String {
    let mut str = s.into_bytes();
    let mut last_pos = 0usize;
    let mut cur_pos = max_line_length;
    while cur_pos < str.len() {
        let newline_pos = str[..=cur_pos].iter().rposition(|&c| c == b'\n');
        match newline_pos {
            Some(nl) if nl > last_pos => {
                last_pos = cur_pos;
                cur_pos = nl + max_line_length + 1;
            }
            _ => {
                // no newline within next wrap chars, add one
                let space_pos = str[..=cur_pos].iter().rposition(|&c| c == b' ');
                last_pos = cur_pos;
                match space_pos {
                    None => cur_pos += 1, // no spaces, go long
                    Some(sp) => {
                        str[sp] = b'\n';
                        cur_pos = sp + max_line_length + 1;
                    }
                }
            }
        }
    }
    String::from_utf8_lossy(&str).into_owned()
}

/// Help text for the registered spectrum filters.
/// pwiz: `SpectrumListFactory::usage(detailedHelp, morehelp_prompt, maxLineLength)`
/// (msconvert passes 80 for `maxLineLength`).
pub fn usage(detailed_help: bool, morehelp_prompt: Option<&str>, max_line_length: usize) -> String {
    let mut oss = String::from("\nSpectrum List Filters\n=====================\n");
    if !detailed_help {
        if let Some(p) = morehelp_prompt {
            oss.push_str(p);
            oss.push('\n');
        }
    } else {
        oss.push('\n');
        oss.push_str("Note: Filters are applied sequentially in the order that you list them, and the sequence order ");
        oss.push_str("can make a large difference in your output.  In particular, the peakPicking filter must be first ");
        oss.push_str("in line if you wish to use the vendor-supplied centroiding algorithms since these use the vendor ");
        oss.push_str("DLLs, which only operate on raw untransformed data.\n\n");
        oss.push_str(INT_SET_HELP);
    }
    for e in spectrum_filters() {
        if detailed_help {
            oss.push_str(&format!(
                "{} {}\n{}\n\n",
                e.info.name, e.info.usage, e.info.details
            ));
        } else {
            oss.push_str(&format!("{} {}\n", e.info.name, e.info.usage));
        }
    }
    oss.push('\n');
    word_wrap(oss, max_line_length)
}

/// Detailed help for one spectrum filter, or the list of filter names.
/// pwiz: `SpectrumListFactory::usage(const std::string& detailedHelpForFilter)`.
pub fn usage_for(detailed_help_for_filter: &str) -> String {
    let filters: Vec<_> = spectrum_filters().collect();
    if let Some(e) = filters
        .iter()
        .find(|e| e.info.name == detailed_help_for_filter)
    {
        return format!("{} {}\n{}\n", e.info.name, e.info.usage, e.info.details);
    }
    let mut oss =
        format!("Invalid filter name: {detailed_help_for_filter}\n\nSupported filters are:\n");
    for e in filters {
        oss.push_str(e.info.name);
        oss.push('\n');
    }
    oss
}

/// Help text for the registered chromatogram filters.
/// pwiz: `ChromatogramListFactory::usage(detailedHelp, morehelp_prompt, maxLineLength)`.
pub fn chromatogram_usage(
    detailed_help: bool,
    morehelp_prompt: Option<&str>,
    max_line_length: usize,
) -> String {
    let mut oss = String::from("\nChromatogram List Filters\n=========================\n");
    if !detailed_help {
        if let Some(p) = morehelp_prompt {
            oss.push_str(p);
            oss.push('\n');
        }
    } else {
        oss.push('\n');
        oss.push_str("Note: Filters are applied sequentially in the order that you list them, and the sequence order ");
        oss.push_str("can make a large difference in your output.\n\n");
        oss.push_str(INT_SET_HELP);
    }
    for e in chromatogram_filters() {
        if detailed_help {
            oss.push_str(&format!(
                "{} {}\n{}\n\n",
                e.info.name, e.info.usage, e.info.details
            ));
        } else {
            oss.push_str(&format!("{} {}\n", e.info.name, e.info.usage));
        }
    }
    oss.push('\n');
    word_wrap(oss, max_line_length)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_split() {
        assert_eq!(
            split_command("index [3,7]"),
            ("index".to_string(), " [3,7]".to_string())
        );
        assert_eq!(
            split_command("stripIT"),
            ("stripIT".to_string(), String::new())
        );
        // pwiz takes substr(command.size()) of the untrimmed text
        assert_eq!(
            split_command(" msLevel 2"),
            ("msLevel".to_string(), "l 2".to_string())
        );
    }

    #[test]
    fn word_wrap_matches_pwiz_rules() {
        assert_eq!(word_wrap("aaa bbb ccc".into(), 5), "aaa\nbbb\nccc");
        assert_eq!(word_wrap("ab\ncd efgh ij".into(), 4), "ab\ncd\nefgh\nij");
        assert_eq!(word_wrap("abcdefgh ij".into(), 4), "abcdefgh\nij");
    }
}
