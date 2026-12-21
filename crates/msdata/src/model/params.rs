// Ported from ProteoWizard pwiz/data/common/ParamTypes.hpp and ParamTypes.cpp at ed8dc8a (Apache-2.0). See NOTICE.

//! cvParam / userParam / paramGroup containers.
//!
//! pwiz counterpart: `pwiz/data/common/ParamTypes.hpp` (`pwiz::data`).
//! Values are kept as text exactly like pwiz; typed access goes through
//! [`CVParam::value_as`] with pwiz's `lexical_cast` rules.

use crate::model::diff;
use crate::model::error::Result;
use crate::model::lexical::{
    CvParamValue, LexicalCast, RealConvertPolicy, SetValue, to_string_f64,
};
use rawbridge_cv::{
    CVID, CVID_Unknown, MS_minute_OBSOLETE, MS_second_OBSOLETE, UO_hour, UO_microsecond,
    UO_millisecond, UO_minute, UO_nanosecond, UO_picosecond, UO_second, cv_is_a, cv_term_info,
};
use std::fmt;
use std::sync::Arc;

/// A tag-value pair whose tag comes from the controlled vocabulary.
///
/// pwiz counterpart: `pwiz::data::CVParam`. `units` is `CVID_Unknown` when absent.
#[derive(Clone, Debug, Default)]
pub struct CVParam {
    /// The term (pwiz `cvid`).
    pub cvid: CVID,
    /// The value as text (pwiz `value`).
    pub value: String,
    /// Unit term or `CVID_Unknown` (pwiz `units`).
    pub units: CVID,
}

impl CVParam {
    /// Non-valued cvParam. pwiz: `CVParam(CVID)`.
    pub fn new(cvid: CVID) -> Self {
        CVParam {
            cvid,
            value: String::new(),
            units: CVID_Unknown,
        }
    }

    /// Valued cvParam without units. pwiz: `CVParam(cvid, value)`; numbers are
    /// formatted with `boost::lexical_cast<std::string>` (17 significant digits
    /// for `double`), `bool` as `"true"`/`"false"`.
    pub fn with_value(cvid: CVID, value: impl CvParamValue) -> Self {
        CVParam {
            cvid,
            value: value.cv_param_value_string(),
            units: CVID_Unknown,
        }
    }

    /// Valued cvParam with units. pwiz: `CVParam(cvid, value, units)`.
    pub fn with_units(cvid: CVID, value: impl CvParamValue, units: CVID) -> Self {
        CVParam {
            cvid,
            value: value.cv_param_value_string(),
            units,
        }
    }

    /// Typed value access. pwiz: `CVParam::valueAs<T>()` (empty value gives
    /// `lexical_cast<T>(0)`; `bool` is `value == "true"`).
    pub fn value_as<T: LexicalCast>(&self) -> Result<T> {
        T::param_value_as(&self.value)
    }

    /// Term name. pwiz: `CVParam::name()`.
    pub fn name(&self) -> &'static str {
        cv_term_info(self.cvid).name
    }

    /// Unit term name. pwiz: `CVParam::unitsName()`.
    pub fn units_name(&self) -> &'static str {
        cv_term_info(self.units).name
    }

    /// Value converted to seconds using the units (0 if the units are not a
    /// known time unit). pwiz: `CVParam::timeInSeconds()`.
    pub fn time_in_seconds(&self) -> Result<f64> {
        Ok(time_in_seconds_helper(self.units, self.value_as::<f64>()?))
    }

    /// Value without scientific notation. pwiz: `CVParam::valueFixedNotation()`.
    pub fn value_fixed_notation(&self) -> Result<String> {
        if self.value.contains(['e', 'E']) {
            Ok(to_string_f64(
                self.value_as::<f64>()?,
                RealConvertPolicy::FixedNotation,
            ))
        } else {
            Ok(self.value.clone())
        }
    }

    /// True iff cvid and units are unknown and the value is empty. pwiz: `CVParam::empty()`.
    pub fn empty(&self) -> bool {
        self.cvid == CVID_Unknown && self.value.is_empty() && self.units == CVID_Unknown
    }
}

impl From<CVID> for CVParam {
    /// pwiz's implicit `CVParam(CVID)` conversion (e.g. `cvParams.push_back(MS_MSn_spectrum)`).
    fn from(cvid: CVID) -> Self {
        CVParam::new(cvid)
    }
}

impl PartialEq for CVParam {
    /// pwiz `CVParam::operator==`: cvid, value text and units all equal.
    fn eq(&self, that: &Self) -> bool {
        self.cvid == that.cvid && self.value == that.value && self.units == that.units
    }
}

impl Eq for CVParam {}

impl PartialEq<CVID> for CVParam {
    /// pwiz compares against `CVParam(cvid)` via implicit conversion, so the
    /// value must be empty and the units unknown too.
    fn eq(&self, cvid: &CVID) -> bool {
        *self == CVParam::new(*cvid)
    }
}

impl fmt::Display for CVParam {
    /// pwiz `operator<<(ostream&, const CVParam&)`: `name: value unit(s)`.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(cv_term_info(self.cvid).name)?;
        if !self.value.is_empty() {
            write!(f, ": {}", self.value)?;
        }
        if self.units != CVID_Unknown {
            write!(f, " {}(s)", cv_term_info(self.units).name)?;
        }
        Ok(())
    }
}

/// pwiz `timeInSecondsHelper`.
pub fn time_in_seconds_helper(units: CVID, value: f64) -> f64 {
    if units == UO_second {
        value
    } else if units == UO_minute {
        value * 60.0
    } else if units == UO_hour {
        value * 3600.0
    } else if units == UO_millisecond {
        value * 1e-3
    } else if units == UO_microsecond {
        value * 1e-6
    } else if units == UO_nanosecond {
        value * 1e-9
    } else if units == UO_picosecond {
        value * 1e-12
    } else if units == MS_second_OBSOLETE {
        value
    } else if units == MS_minute_OBSOLETE {
        value * 60.0
    } else {
        0.0
    }
}

/// Predicate: exact cvid match. pwiz: `CVParamIs`.
pub fn cv_param_is(cvid: CVID) -> impl Fn(&CVParam) -> bool {
    move |p| p.cvid == cvid
}

/// Predicate: cvid is_a the given term. pwiz: `CVParamIsChildOf`.
pub fn cv_param_is_child_of(cvid: CVID) -> impl Fn(&CVParam) -> bool {
    move |p| cv_is_a(p.cvid, cvid)
}

/// Uncontrolled user parameter.
///
/// pwiz counterpart: `pwiz::data::UserParam`.
#[derive(Clone, Debug, Default)]
pub struct UserParam {
    /// Parameter name (pwiz `name`).
    pub name: String,
    /// Parameter value (pwiz `value`).
    pub value: String,
    /// Datatype, e.g. `xsd:float` (pwiz `type`).
    pub type_: String,
    /// Unit term or `CVID_Unknown` (pwiz `units`).
    pub units: CVID,
}

impl UserParam {
    /// pwiz `UserParam(name, value, type, units)`.
    pub fn new(
        name: impl Into<String>,
        value: impl Into<String>,
        type_: impl Into<String>,
        units: CVID,
    ) -> Self {
        UserParam {
            name: name.into(),
            value: value.into(),
            type_: type_.into(),
            units,
        }
    }

    /// Name-only user param, as pwiz's defaulted constructor arguments give.
    pub fn named(name: impl Into<String>) -> Self {
        UserParam::new(name, "", "", CVID_Unknown)
    }

    /// Value converted to seconds. pwiz: `UserParam::timeInSeconds()`.
    pub fn time_in_seconds(&self) -> Result<f64> {
        Ok(time_in_seconds_helper(self.units, self.value_as::<f64>()?))
    }

    /// Typed value access. pwiz: `UserParam::valueAs<T>()`.
    pub fn value_as<T: LexicalCast>(&self) -> Result<T> {
        T::param_value_as(&self.value)
    }

    /// True iff all fields are empty/unknown. pwiz: `UserParam::empty()`.
    pub fn empty(&self) -> bool {
        self.name.is_empty()
            && self.value.is_empty()
            && self.type_.is_empty()
            && self.units == CVID_Unknown
    }
}

impl PartialEq for UserParam {
    /// pwiz `UserParam::operator==`.
    fn eq(&self, that: &Self) -> bool {
        self.name == that.name
            && self.value == that.value
            && self.type_ == that.type_
            && self.units == that.units
    }
}

impl Eq for UserParam {}

/// Shared reference to a ParamGroup. pwiz: `ParamGroupPtr` (`boost::shared_ptr<ParamGroup>`).
pub type ParamGroupPtr = Arc<ParamGroup>;

/// Base for elements that hold cvParams, userParams and paramGroup references.
///
/// pwiz counterpart: `pwiz::data::ParamContainer`. Structs that inherit it in
/// pwiz embed it as `params` and deref to it, so `spectrum.cv_param(MS_ms_level)`
/// works as in pwiz.
#[derive(Clone, Debug, Default)]
pub struct ParamContainer {
    /// References to ParamGroups (pwiz `paramGroupPtrs`).
    pub param_group_ptrs: Vec<ParamGroupPtr>,
    /// Controlled vocabulary terms (pwiz `cvParams`).
    pub cv_params: Vec<CVParam>,
    /// Uncontrolled user terms (pwiz `userParams`).
    pub user_params: Vec<UserParam>,
}

impl ParamContainer {
    /// First cvParam with exactly `cvid`, searching own params then param
    /// groups recursively; `CVParam(CVID_Unknown)` if absent. pwiz: `cvParam(CVID)`.
    pub fn cv_param(&self, cvid: CVID) -> CVParam {
        if let Some(p) = self.cv_params.iter().find(|p| p.cvid == cvid) {
            return p.clone();
        }
        for pg in &self.param_group_ptrs {
            let r = pg.cv_param(cvid);
            if r.cvid != CVID_Unknown {
                return r;
            }
        }
        CVParam::default()
    }

    /// Borrowing form of [`cv_param`](Self::cv_param) (no pwiz counterpart; avoids the copy).
    pub fn cv_param_ref(&self, cvid: CVID) -> Option<&CVParam> {
        self.cv_params.iter().find(|p| p.cvid == cvid).or_else(|| {
            self.param_group_ptrs
                .iter()
                .find_map(|pg| pg.cv_param_ref(cvid))
        })
    }

    /// First cvParam whose cvid is_a `cvid` (recursive). pwiz: `cvParamChild(CVID)`.
    pub fn cv_param_child(&self, cvid: CVID) -> CVParam {
        if let Some(p) = self.cv_params.iter().find(|p| cv_is_a(p.cvid, cvid)) {
            return p.clone();
        }
        for pg in &self.param_group_ptrs {
            let r = pg.cv_param_child(cvid);
            if r.cvid != CVID_Unknown {
                return r;
            }
        }
        CVParam::default()
    }

    /// Borrowing form of [`cv_param_child`](Self::cv_param_child).
    pub fn cv_param_child_ref(&self, cvid: CVID) -> Option<&CVParam> {
        self.cv_params
            .iter()
            .find(|p| cv_is_a(p.cvid, cvid))
            .or_else(|| {
                self.param_group_ptrs
                    .iter()
                    .find_map(|pg| pg.cv_param_child_ref(cvid))
            })
    }

    /// Value of `cv_param(cvid)`, or `default` if absent. pwiz: `cvParamValueOrDefault`.
    pub fn cv_param_value_or_default<T: LexicalCast>(&self, cvid: CVID, default: T) -> Result<T> {
        let p = self.cv_param(cvid);
        if p.empty() {
            Ok(default)
        } else {
            p.value_as::<T>()
        }
    }

    /// Value of `cv_param_child(cvid)`, or `default` if absent. pwiz: `cvParamChildValueOrDefault`.
    pub fn cv_param_child_value_or_default<T: LexicalCast>(
        &self,
        cvid: CVID,
        default: T,
    ) -> Result<T> {
        let p = self.cv_param_child(cvid);
        if p.empty() {
            Ok(default)
        } else {
            p.value_as::<T>()
        }
    }

    /// All cvParams that are_a `cvid`: own first, then each param group's. pwiz: `cvParamChildren`.
    pub fn cv_param_children(&self, cvid: CVID) -> Vec<CVParam> {
        let mut results: Vec<CVParam> = self
            .cv_params
            .iter()
            .filter(|p| cv_is_a(p.cvid, cvid))
            .cloned()
            .collect();
        for pg in &self.param_group_ptrs {
            results.extend(pg.cv_param_children(cvid));
        }
        results
    }

    /// True iff a cvParam with exactly `cvid` exists (recursive). pwiz: `hasCVParam`.
    pub fn has_cv_param(&self, cvid: CVID) -> bool {
        self.cv_param(cvid).cvid != CVID_Unknown
    }

    /// True iff a cvParam that is_a `cvid` exists (recursive). pwiz: `hasCVParamChild`.
    pub fn has_cv_param_child(&self, cvid: CVID) -> bool {
        self.cv_param_child(cvid).cvid != CVID_Unknown
    }

    /// First local userParam named `name`, or an empty one (not recursive). pwiz: `userParam`.
    pub fn user_param(&self, name: &str) -> UserParam {
        self.user_params
            .iter()
            .find(|u| u.name == name)
            .cloned()
            .unwrap_or_default()
    }

    /// Sets the first local cvParam with `cvid` to (value, units), or appends one.
    ///
    /// pwiz: `ParamContainer::set(cvid, value, units)`. The value conversion is
    /// pwiz's overload set: `f64` via `toString(double)` (12 fractional digits,
    /// e.g. `5.0`), `f32` with 5 digits, integers in decimal, `bool` as
    /// `"true"`/`"false"`, strings as given.
    pub fn set(&mut self, cvid: CVID, value: impl SetValue, units: CVID) {
        let value = value.set_value_string();
        if let Some(p) = self.cv_params.iter_mut().find(|p| p.cvid == cvid) {
            p.value = value;
            p.units = units;
            return;
        }
        self.cv_params.push(CVParam { cvid, value, units });
    }

    /// `set(cvid, value)` with no units (pwiz default argument).
    pub fn set_value(&mut self, cvid: CVID, value: impl SetValue) {
        self.set(cvid, value, CVID_Unknown);
    }

    /// `set(cvid)`: non-valued term (pwiz default arguments `""`, `CVID_Unknown`).
    pub fn set_cv(&mut self, cvid: CVID) {
        self.set(cvid, "", CVID_Unknown);
    }

    /// True iff no params and no param groups. pwiz: `ParamContainer::empty()`.
    pub fn empty(&self) -> bool {
        self.param_group_ptrs.is_empty() && self.cv_params.is_empty() && self.user_params.is_empty()
    }

    /// Clears all three collections. pwiz: `ParamContainer::clear()`.
    pub fn clear(&mut self) {
        self.param_group_ptrs.clear();
        self.cv_params.clear();
        self.user_params.clear();
    }
}

impl PartialEq for ParamContainer {
    /// pwiz `ParamContainer::operator==`: `!Diff<ParamContainer>(a, b)`, i.e.
    /// order-insensitive set comparison with pwiz's numeric tolerance (1e-6)
    /// for cvParam values and deep comparison of param groups.
    fn eq(&self, that: &Self) -> bool {
        diff::param_container_same(self, that, &diff::BaseDiffConfig::default())
    }
}

/// A referenceable collection of cvParams and userParams.
///
/// pwiz counterpart: `pwiz::data::ParamGroup` (`ParamContainer` plus `id`).
#[derive(Clone, Debug, Default)]
pub struct ParamGroup {
    /// Identifier referenced by `paramGroupRef` (pwiz `id`).
    pub id: String,
    /// Inherited ParamContainer.
    pub params: ParamContainer,
}

impl ParamGroup {
    /// pwiz `ParamGroup(id)`.
    pub fn new(id: impl Into<String>) -> Self {
        ParamGroup {
            id: id.into(),
            params: ParamContainer::default(),
        }
    }

    /// True iff id is empty and the container is empty. pwiz: `ParamGroup::empty()`.
    pub fn empty(&self) -> bool {
        self.id.is_empty() && self.params.empty()
    }
}

impl PartialEq for ParamGroup {
    /// pwiz `Diff<ParamGroup>`: ids and containers the same.
    fn eq(&self, that: &Self) -> bool {
        self.id == that.id && self.params == that.params
    }
}

/// Implements `Deref`/`DerefMut` to the embedded `params: ParamContainer`,
/// mirroring pwiz's `struct X : public ParamContainer`.
#[macro_export]
macro_rules! impl_param_container {
    ($($t:ty),* $(,)?) => {$(
        impl ::std::ops::Deref for $t {
            type Target = $crate::model::params::ParamContainer;
            fn deref(&self) -> &Self::Target {
                &self.params
            }
        }
        impl ::std::ops::DerefMut for $t {
            fn deref_mut(&mut self) -> &mut Self::Target {
                &mut self.params
            }
        }
    )*};
}

impl_param_container!(ParamGroup);
