//! Parameters: the mzPeak `parameters` list (CURIE accession, name, one typed value slot,
//! unit), conversion from and to pwiz cvParams and userParams, and promotion of parameters to
//! their own columns.
//!
//! Two rawbridge sidecar columns keep the conversion lossless (both are `opt_` columns, so
//! other readers ignore them):
//! - `opt_user_param_types`: the `xsd:` type of each userParam of the row, in traversal order
//!   (mzPeak parameters have no type).
//! - `opt_param_order`: where promoted parameters stood among the cvParams of each parameter
//!   container of the row, when that differs from "promoted first, in column order, then the
//!   `parameters` list".

use rawbridge_cv::{
    CVID, CVID_Unknown, cv_is_a, cv_term_info, cv_term_info_by_id, try_cv_term_info,
};
use rawbridge_msdata::model::{CVParam, ParamContainer, UserParam};
use serde_json::{Map, Value, json};

/// A parameter value: one of the four typed slots, or null.
#[derive(Clone, Debug, PartialEq)]
pub enum PVal {
    /// All slots null.
    Null,
    /// `integer` slot.
    Int(i64),
    /// `float` slot.
    Float(f64),
    /// `string` slot.
    Str(String),
    /// `boolean` slot.
    Bool(bool),
}

/// One mzPeak parameter.
#[derive(Clone, Debug, PartialEq)]
pub struct MzParam {
    /// CURIE, `None` for an uncontrolled (user) parameter.
    pub accession: Option<String>,
    /// Name.
    pub name: String,
    /// Value.
    pub value: PVal,
    /// Unit CURIE.
    pub unit: Option<String>,
}

/// Shortest decimal text that parses back to `x` (exponent form outside 1e-5..1e16).
pub fn fmt_f64(x: f64) -> String {
    let a = x.abs();
    if x == 0.0 || !x.is_finite() || (1e-5..1e16).contains(&a) {
        format!("{x}")
    } else {
        format!("{x:e}")
    }
}

/// [`fmt_f64`] for a value stored as 32-bit float.
pub fn fmt_f32(x: f32) -> String {
    let a = x.abs();
    if x == 0.0 || !x.is_finite() || (1e-5..1e16).contains(&a) {
        format!("{x}")
    } else {
        format!("{x:e}")
    }
}

impl PVal {
    /// The value as pwiz text.
    pub fn text(&self) -> String {
        match self {
            PVal::Null => String::new(),
            PVal::Int(i) => i.to_string(),
            PVal::Float(f) => fmt_f64(*f),
            PVal::Str(s) => s.clone(),
            PVal::Bool(b) => b.to_string(),
        }
    }
}

/// Typed slot for a userParam value: only when the text comes back exactly.
fn classify_exact(text: &str) -> PVal {
    if text.is_empty() {
        return PVal::Null;
    }
    if let Ok(i) = text.parse::<i64>()
        && i.to_string() == text
    {
        return PVal::Int(i);
    }
    if let Ok(f) = text.parse::<f64>()
        && fmt_f64(f) == text
    {
        return PVal::Float(f);
    }
    match text {
        "true" => PVal::Bool(true),
        "false" => PVal::Bool(false),
        _ => PVal::Str(text.to_string()),
    }
}

/// Typed slot for a cvParam value. Numbers are typed even when their text is not canonical
/// ("35.0"): cvParam values are numbers to every consumer, and the text comes back in
/// shortest form.
fn classify_cv(text: &str) -> PVal {
    if text.is_empty() {
        return PVal::Null;
    }
    if let Ok(i) = text.parse::<i64>()
        && i.to_string() == text
    {
        return PVal::Int(i);
    }
    let numeric = text
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'+' | b'e' | b'E'));
    if numeric && let Ok(f) = text.parse::<f64>() {
        return PVal::Float(f);
    }
    classify_exact(text)
}

/// CURIE of a term, `None` for `CVID_Unknown`.
pub fn curie(cvid: CVID) -> Option<String> {
    if cvid == CVID_Unknown {
        None
    } else {
        Some(cv_term_info(cvid).id.to_string())
    }
}

/// Term for a CURIE, `None` when unknown to this build's CV.
pub fn cvid_of(curie: &str) -> Option<CVID> {
    cv_term_info_by_id(curie)
        .ok()
        .map(|t| t.cvid)
        .filter(|c| *c != CVID_Unknown)
}

/// mzPeak form of a cvParam.
pub fn from_cv(p: &CVParam) -> MzParam {
    MzParam {
        accession: Some(cv_term_info(p.cvid).id.to_string()),
        name: cv_term_info(p.cvid).name.to_string(),
        value: classify_cv(&p.value),
        unit: curie(p.units),
    }
}

/// mzPeak form of a userParam (its type goes to the sidecar).
pub fn from_user(p: &UserParam) -> MzParam {
    MzParam {
        accession: None,
        name: p.name.clone(),
        value: classify_exact(&p.value),
        unit: curie(p.units),
    }
}

/// Collects, for one row, the `xsd:` types of its userParams and the param group references
/// of each of its parameter containers.
#[derive(Default)]
pub struct TypeSink {
    types: Vec<String>,
    refs: Vec<String>,
    any_ref: bool,
}

impl TypeSink {
    /// Records the type of the next userParam.
    pub fn push(&mut self, t: &str) {
        self.types.push(t.to_string());
    }
    /// Records the param group references of the next container.
    pub fn refs(&mut self, pc: &ParamContainer) {
        for g in &pc.param_group_ptrs {
            self.any_ref = true;
            self.refs.push(g.id.clone());
        }
        self.refs.push(String::new());
    }
    /// The row's sidecar values (types, group references): `None` when there is nothing to keep.
    pub fn finish(self) -> (Option<Vec<String>>, Option<Vec<String>>) {
        let types = (!self.types.iter().all(|t| t.is_empty())).then_some(self.types);
        (types, self.any_ref.then_some(self.refs))
    }
}

/// Hands out what a [`TypeSink`] recorded.
#[derive(Default)]
pub struct TypeCursor {
    types: Vec<String>,
    pos: usize,
    refs: Vec<String>,
    rpos: usize,
    groups: Vec<rawbridge_msdata::model::ParamGroupPtr>,
}

impl TypeCursor {
    /// Cursor over a row's sidecar values; `groups` resolves param group ids.
    pub fn new(
        types: Option<Vec<String>>,
        refs: Option<Vec<String>>,
        groups: &[rawbridge_msdata::model::ParamGroupPtr],
    ) -> Self {
        TypeCursor {
            types: types.unwrap_or_default(),
            pos: 0,
            refs: refs.unwrap_or_default(),
            rpos: 0,
            groups: groups.to_vec(),
        }
    }
    fn next(&mut self) -> String {
        let t = self.types.get(self.pos).cloned().unwrap_or_default();
        self.pos += 1;
        t
    }
    /// Re-folds the next container's inline group parameters into group references.
    pub fn fold(&mut self, pc: &mut ParamContainer) {
        let mut ids = Vec::new();
        while let Some(id) = self.refs.get(self.rpos) {
            self.rpos += 1;
            if id.is_empty() {
                break;
            }
            ids.push(id.clone());
        }
        for id in ids {
            let Some(g) = self.groups.iter().find(|g| g.id == id).cloned() else {
                continue;
            };
            for gp in &g.params.cv_params {
                if let Some(k) = pc
                    .cv_params
                    .iter()
                    .position(|p| p.cvid == gp.cvid && p.units == gp.units)
                {
                    pc.cv_params.remove(k);
                }
            }
            for gp in &g.params.user_params {
                if let Some(k) = pc.user_params.iter().position(|p| p.name == gp.name) {
                    pc.user_params.remove(k);
                }
            }
            pc.param_group_ptrs.push(g);
        }
    }
}

/// cvParams then userParams of `pc`, with referenced param groups expanded in front.
pub fn container_params(pc: &ParamContainer, types: &mut TypeSink) -> Vec<MzParam> {
    types.refs(pc);
    let mut out = Vec::new();
    for g in &pc.param_group_ptrs {
        out.extend(g.params.cv_params.iter().map(from_cv));
    }
    out.extend(pc.cv_params.iter().map(from_cv));
    for g in &pc.param_group_ptrs {
        for u in &g.params.user_params {
            types.push(&u.type_);
            out.push(from_user(u));
        }
    }
    for u in &pc.user_params {
        types.push(&u.type_);
        out.push(from_user(u));
    }
    out
}

/// Only the cvParams of `params` that are not promoted, as written by [`split_container`].
pub fn split_container(
    pc: &ParamContainer,
    specs: &[Promo],
    types: &mut TypeSink,
    order: &mut OrderSink,
) -> (Vec<Option<PromoValue>>, Vec<MzParam>) {
    types.refs(pc);
    let mut cvs: Vec<CVParam> = Vec::new();
    for g in &pc.param_group_ptrs {
        cvs.extend(g.params.cv_params.iter().cloned());
    }
    cvs.extend(pc.cv_params.iter().cloned());
    let enc = encode(&cvs, specs);
    order.push(enc.order);
    let mut out: Vec<MzParam> = enc.rest.iter().map(from_cv).collect();
    for g in &pc.param_group_ptrs {
        for u in &g.params.user_params {
            types.push(&u.type_);
            out.push(from_user(u));
        }
    }
    for u in &pc.user_params {
        types.push(&u.type_);
        out.push(from_user(u));
    }
    (enc.values, out)
}

/// cvParam or userParam from an mzPeak parameter. An accession this build does not know
/// becomes a userParam named by the parameter's name.
pub fn to_model(p: &MzParam, types: &mut TypeCursor) -> Result<CVParam, UserParam> {
    let units = p.unit.as_deref().and_then(cvid_of).unwrap_or(CVID_Unknown);
    if let Some(acc) = &p.accession
        && let Some(cvid) = cvid_of(acc)
    {
        return Ok(CVParam {
            cvid,
            value: p.value.text(),
            units,
        });
    }
    let type_ = if p.accession.is_none() {
        types.next()
    } else {
        String::new()
    };
    Err(UserParam {
        name: p.name.clone(),
        value: p.value.text(),
        type_,
        units,
    })
}

/// Rebuilds a container: promoted parameters merged back (by `order`), then the rest.
pub fn join_container(
    specs: &[Promo],
    values: &[Option<PromoValue>],
    rest: &[MzParam],
    types: &mut TypeCursor,
    order: &mut OrderCursor,
) -> ParamContainer {
    let mut pc = ParamContainer::default();
    let mut rest_cv = Vec::new();
    for p in rest {
        match to_model(p, types) {
            Ok(cv) => rest_cv.push(cv),
            Err(u) => pc.user_params.push(u),
        }
    }
    pc.cv_params = decode(specs, values, rest_cv, order.next());
    types.fold(&mut pc);
    pc
}

/// Plain container (no promoted columns).
pub fn plain_container(rest: &[MzParam], types: &mut TypeCursor) -> ParamContainer {
    let mut pc = ParamContainer::default();
    for p in rest {
        match to_model(p, types) {
            Ok(cv) => pc.cv_params.push(cv),
            Err(u) => pc.user_params.push(u),
        }
    }
    types.fold(&mut pc);
    pc
}

// ---------------------------------------------------------------------------------------------
// JSON (file-level metadata)
// ---------------------------------------------------------------------------------------------

fn value_json(v: &PVal) -> Value {
    match v {
        PVal::Null => Value::Null,
        PVal::Int(i) => json!(i),
        PVal::Float(f) => serde_json::Number::from_f64(*f)
            .map(Value::Number)
            .unwrap_or_else(|| Value::String(fmt_f64(*f))),
        PVal::Str(s) => Value::String(s.clone()),
        PVal::Bool(b) => Value::Bool(*b),
    }
}

fn param_json(p: &MzParam, xsd_type: Option<&str>) -> Value {
    let mut m = Map::new();
    m.insert("name".into(), Value::String(p.name.clone()));
    m.insert(
        "accession".into(),
        p.accession.clone().map_or(Value::Null, Value::String),
    );
    m.insert("value".into(), value_json(&p.value));
    if let Some(u) = &p.unit {
        m.insert("unit".into(), Value::String(u.clone()));
    }
    if let Some(t) = xsd_type.filter(|t| !t.is_empty()) {
        m.insert("opt_xsd_type".into(), Value::String(t.to_string()));
    }
    Value::Object(m)
}

/// Writes `pc` into a JSON object: `parameters` (referenced param groups expanded first, so
/// readers that know nothing of param groups see everything) and `opt_param_group_refs`.
pub fn container_json(obj: &mut Map<String, Value>, pc: &ParamContainer) {
    let mut list = Vec::new();
    let mut push_pc = |pc: &ParamContainer| {
        for c in &pc.cv_params {
            list.push(param_json(&from_cv(c), None));
        }
        for u in &pc.user_params {
            list.push(param_json(&from_user(u), Some(&u.type_)));
        }
    };
    for g in &pc.param_group_ptrs {
        push_pc(&g.params);
    }
    push_pc(pc);
    obj.insert("parameters".into(), Value::Array(list));
    if !pc.param_group_ptrs.is_empty() {
        obj.insert(
            "opt_param_group_refs".into(),
            Value::Array(
                pc.param_group_ptrs
                    .iter()
                    .map(|g| Value::String(g.id.clone()))
                    .collect(),
            ),
        );
    }
}

/// A parameter from JSON, with its `opt_xsd_type`.
fn json_param(v: &Value) -> (MzParam, String) {
    let s = |k: &str| v.get(k).and_then(Value::as_str).map(str::to_string);
    let value = match v.get("value") {
        None | Some(Value::Null) => PVal::Null,
        Some(Value::Bool(b)) => PVal::Bool(*b),
        Some(Value::Number(n)) => match n.as_i64() {
            Some(i) => PVal::Int(i),
            None => PVal::Float(n.as_f64().unwrap_or(f64::NAN)),
        },
        Some(Value::String(t)) => PVal::Str(t.clone()),
        Some(other) => PVal::Str(other.to_string()),
    };
    (
        MzParam {
            accession: s("accession"),
            name: s("name").unwrap_or_default(),
            value,
            unit: s("unit"),
        },
        s("opt_xsd_type").unwrap_or_default(),
    )
}

/// Reads a container written by [`container_json`]; `groups` resolves param group ids.
pub fn json_container(
    obj: &Value,
    groups: &[rawbridge_msdata::model::ParamGroupPtr],
) -> ParamContainer {
    let mut pc = ParamContainer::default();
    let mut skip = 0usize;
    if let Some(refs) = obj.get("opt_param_group_refs").and_then(Value::as_array) {
        for r in refs.iter().filter_map(Value::as_str) {
            if let Some(g) = groups.iter().find(|g| g.id == r) {
                skip += g.params.cv_params.len() + g.params.user_params.len();
                pc.param_group_ptrs.push(g.clone());
            }
        }
    }
    let list = obj
        .get("parameters")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or_default();
    for v in list.iter().skip(skip) {
        let (p, t) = json_param(v);
        let mut cursor = TypeCursor::new(Some(vec![t]), None, &[]);
        match to_model(&p, &mut cursor) {
            Ok(cv) => pc.cv_params.push(cv),
            Err(u) => pc.user_params.push(u),
        }
    }
    pc
}

// ---------------------------------------------------------------------------------------------
// Promotion to columns
// ---------------------------------------------------------------------------------------------

/// How a promoted column stores its parameter.
#[derive(Clone, Copy, Debug)]
pub enum Kind {
    /// Integer value within the inclusive range.
    Int(i64, i64),
    /// 64-bit float value.
    Float,
    /// 32-bit float value (the specification's type for scan window limits).
    F32,
    /// Non-empty string value.
    Str,
    /// CURIE of a value-less child term of the given parent (`term_marker`).
    Term,
    /// `scan polarity` as `1` (positive scan) or `-1` (negative scan).
    Polarity,
    /// An ion mobility measurement: value column plus `ion_mobility_type` column.
    IonMobility,
}

/// A promoted column.
#[derive(Clone, Copy, Debug)]
pub struct Promo {
    /// Column name (path within its group).
    pub column: &'static str,
    /// The term (the parent term for [`Kind::Term`]).
    pub term: CVID,
    /// Storage.
    pub kind: Kind,
    /// Accepted units and the factor converting each to the column's unit (the first one,
    /// which the column mapping declares). Empty: the parameter must have no unit.
    pub units: &'static [(CVID, f64)],
}

/// A promoted value.
#[derive(Clone, Debug, PartialEq)]
pub enum PromoValue {
    /// Integer (also polarity).
    Int(i64),
    /// Float, already in the column's unit.
    Float(f64),
    /// String or CURIE.
    Str(String),
    /// Ion mobility value and its term.
    Im(f64, CVID),
}

/// Ion mobility terms that may be promoted, with the unit each must carry.
pub const ION_MOBILITY_TERMS: &[(CVID, CVID)] = &[
    (
        rawbridge_cv::MS_inverse_reduced_ion_mobility,
        rawbridge_cv::MS_volt_second_per_square_centimeter,
    ),
    (
        rawbridge_cv::MS_ion_mobility_drift_time,
        rawbridge_cv::UO_millisecond,
    ),
    (
        rawbridge_cv::MS_FAIMS_compensation_voltage,
        rawbridge_cv::UO_volt,
    ),
];

fn unit_variant(units: &[(CVID, f64)], u: CVID) -> Option<(usize, f64)> {
    if units.is_empty() {
        return (u == CVID_Unknown).then_some((0, 1.0));
    }
    units
        .iter()
        .position(|(c, _)| *c == u)
        .map(|v| (v, units[v].1))
}

fn try_promote(p: &CVParam, spec: &Promo) -> Option<(PromoValue, usize)> {
    match spec.kind {
        Kind::Int(lo, hi) => {
            if p.cvid != spec.term {
                return None;
            }
            let (v, _) = unit_variant(spec.units, p.units)?;
            let i = p
                .value
                .parse::<i64>()
                .ok()
                .filter(|i| (lo..=hi).contains(i))?;
            if i.to_string() != p.value {
                return None;
            }
            Some((PromoValue::Int(i), v))
        }
        Kind::Float | Kind::F32 => {
            if p.cvid != spec.term {
                return None;
            }
            let (v, factor) = unit_variant(spec.units, p.units)?;
            let f = p.value.parse::<f64>().ok()?;
            Some((PromoValue::Float(f * factor), v))
        }
        Kind::Str => (p.cvid == spec.term && p.units == CVID_Unknown && !p.value.is_empty())
            .then(|| (PromoValue::Str(p.value.clone()), 0)),
        Kind::Term => (p.cvid != spec.term
            && cv_is_a(p.cvid, spec.term)
            && p.value.is_empty()
            && p.units == CVID_Unknown)
            .then(|| (PromoValue::Str(cv_term_info(p.cvid).id.to_string()), 0)),
        Kind::Polarity => {
            if !p.value.is_empty() || p.units != CVID_Unknown {
                return None;
            }
            if p.cvid == rawbridge_cv::MS_positive_scan {
                Some((PromoValue::Int(1), 0))
            } else if p.cvid == rawbridge_cv::MS_negative_scan {
                Some((PromoValue::Int(-1), 0))
            } else {
                None
            }
        }
        Kind::IonMobility => {
            let (_, unit) = ION_MOBILITY_TERMS.iter().find(|(t, _)| *t == p.cvid)?;
            if p.units != *unit {
                return None;
            }
            let f = p.value.parse::<f64>().ok()?;
            Some((PromoValue::Im(f, p.cvid), 0))
        }
    }
}

fn demote(spec: &Promo, value: &PromoValue, variant: usize) -> Option<CVParam> {
    let (unit, factor) = spec
        .units
        .get(variant)
        .copied()
        .unwrap_or((CVID_Unknown, 1.0));
    Some(match (spec.kind, value) {
        (Kind::Int(..), PromoValue::Int(i)) => CVParam {
            cvid: spec.term,
            value: i.to_string(),
            units: unit,
        },
        (Kind::Float, PromoValue::Float(f)) => CVParam {
            cvid: spec.term,
            value: fmt_f64(if factor == 1.0 { *f } else { *f / factor }),
            units: unit,
        },
        (Kind::F32, PromoValue::Float(f)) => CVParam {
            cvid: spec.term,
            value: fmt_f32(*f as f32),
            units: unit,
        },
        (Kind::Str, PromoValue::Str(s)) => CVParam {
            cvid: spec.term,
            value: s.clone(),
            units: CVID_Unknown,
        },
        (Kind::Term, PromoValue::Str(s)) => CVParam::new(cvid_of(s)?),
        (Kind::Polarity, PromoValue::Int(i)) => CVParam::new(match i {
            1 => rawbridge_cv::MS_positive_scan,
            -1 => rawbridge_cv::MS_negative_scan,
            _ => return None,
        }),
        (Kind::IonMobility, PromoValue::Im(f, cvid)) => {
            let unit = ION_MOBILITY_TERMS
                .iter()
                .find(|(t, _)| t == cvid)
                .map_or(CVID_Unknown, |(_, u)| *u);
            CVParam {
                cvid: *cvid,
                value: fmt_f64(*f),
                units: unit,
            }
        }
        _ => return None,
    })
}

/// Result of splitting one container's cvParams.
pub struct Encoded {
    /// Promoted values, one slot per spec.
    pub values: Vec<Option<PromoValue>>,
    /// cvParams left in the `parameters` list, in order.
    pub rest: Vec<CVParam>,
    /// Interleaving, `None` when it is the default.
    pub order: Option<Vec<i32>>,
}

/// Splits `cv_params` into promoted values and the rest.
pub fn encode(cv_params: &[CVParam], specs: &[Promo]) -> Encoded {
    let mut values: Vec<Option<PromoValue>> = vec![None; specs.len()];
    let mut rest = Vec::new();
    let mut order = Vec::with_capacity(cv_params.len());
    for p in cv_params {
        let hit = specs.iter().enumerate().find_map(|(j, s)| {
            if values[j].is_some() {
                return None;
            }
            try_promote(p, s).map(|(v, variant)| (j, v, variant))
        });
        match hit {
            Some((j, v, variant)) => {
                values[j] = Some(v);
                order.push((j * 4 + variant) as i32);
            }
            None => {
                rest.push(p.clone());
                order.push(-1);
            }
        }
    }
    let default: Vec<i32> = values
        .iter()
        .enumerate()
        .filter(|(_, v)| v.is_some())
        .map(|(j, _)| (j * 4) as i32)
        .chain(std::iter::repeat_n(-1, rest.len()))
        .collect();
    Encoded {
        values,
        rest,
        order: (order != default).then_some(order),
    }
}

/// Inverse of [`encode`].
pub fn decode(
    specs: &[Promo],
    values: &[Option<PromoValue>],
    rest: Vec<CVParam>,
    order: Option<Vec<i32>>,
) -> Vec<CVParam> {
    let mut out = Vec::with_capacity(rest.len() + values.len());
    let mut rest = rest.into_iter();
    match order {
        None => {
            for (j, v) in values.iter().enumerate() {
                if let Some(v) = v
                    && let Some(p) = demote(&specs[j], v, 0)
                {
                    out.push(p);
                }
            }
            out.extend(rest);
        }
        Some(codes) => {
            for c in codes {
                if c < 0 {
                    out.extend(rest.next());
                } else {
                    let (j, variant) = (c as usize / 4, c as usize % 4);
                    if let Some(Some(v)) = values.get(j)
                        && let Some(p) = demote(&specs[j], v, variant)
                    {
                        out.push(p);
                    }
                }
            }
            out.extend(rest);
        }
    }
    out
}

/// Collects the per-container orders of one row.
#[derive(Default)]
pub struct OrderSink {
    codes: Vec<i32>,
    any: bool,
}

impl OrderSink {
    /// Records the next container's order.
    pub fn push(&mut self, order: Option<Vec<i32>>) {
        if let Some(o) = order {
            self.any = true;
            self.codes.extend(o);
        }
        self.codes.push(-2);
    }
    /// The row's sidecar value: `None` when every container has the default order.
    pub fn finish(self) -> Option<Vec<i32>> {
        self.any.then_some(self.codes)
    }
}

/// Hands out the orders recorded by an [`OrderSink`].
#[derive(Default)]
pub struct OrderCursor {
    codes: Vec<i32>,
    pos: usize,
}

impl OrderCursor {
    /// Cursor over a row's sidecar value.
    pub fn new(codes: Option<Vec<i32>>) -> Self {
        OrderCursor {
            codes: codes.unwrap_or_default(),
            pos: 0,
        }
    }
    /// The next container's order (`None`: default).
    pub fn next(&mut self) -> Option<Vec<i32>> {
        let mut o = Vec::new();
        while let Some(&c) = self.codes.get(self.pos) {
            self.pos += 1;
            if c == -2 {
                break;
            }
            o.push(c);
        }
        (!o.is_empty()).then_some(o)
    }
}

/// Name of a term for column mappings.
pub fn term_name(cvid: CVID) -> &'static str {
    try_cv_term_info(cvid).map_or("", |t| t.name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rawbridge_cv::*;

    const SPECS: &[Promo] = &[
        Promo {
            column: "ms_level",
            term: MS_ms_level,
            kind: Kind::Int(0, 255),
            units: &[],
        },
        Promo {
            column: "spectrum_type",
            term: MS_spectrum_type,
            kind: Kind::Term,
            units: &[],
        },
        Promo {
            column: "base_peak_mz",
            term: MS_base_peak_m_z,
            kind: Kind::Float,
            units: &[(MS_m_z, 1.0), (CVID_Unknown, 1.0)],
        },
    ];

    #[test]
    fn promotion_round_trips_order_and_units() {
        let params = vec![
            CVParam::new(MS_MSn_spectrum),
            CVParam::with_value(MS_ms_level, 2),
            CVParam::new(MS_positive_scan),
            CVParam {
                cvid: MS_base_peak_m_z,
                value: "445.12".into(),
                units: CVID_Unknown,
            },
        ];
        let enc = encode(&params, SPECS);
        assert_eq!(enc.rest.len(), 1);
        assert!(enc.order.is_some());
        let back = decode(SPECS, &enc.values, enc.rest, enc.order);
        assert_eq!(back.len(), 4);
        for (a, b) in params.iter().zip(&back) {
            assert_eq!(a.cvid, b.cvid);
            assert_eq!(a.value, b.value);
            assert_eq!(a.units, b.units);
        }
    }

    #[test]
    fn default_order_is_not_stored() {
        let params = vec![
            CVParam::with_value(MS_ms_level, 1),
            CVParam::new(MS_MS1_spectrum),
            CVParam::new(MS_positive_scan),
        ];
        let enc = encode(&params, SPECS);
        assert!(enc.order.is_none());
    }

    /// Only 1 and -1 name a polarity; another program may write 0 for an unknown one.
    #[test]
    fn unknown_polarity_is_no_term() {
        let spec = Promo {
            column: "scan_polarity",
            term: MS_scan_polarity,
            kind: Kind::Polarity,
            units: &[],
        };
        let term = |i| demote(&spec, &PromoValue::Int(i), 0).map(|p| p.cvid);
        assert_eq!(term(1), Some(MS_positive_scan));
        assert_eq!(term(-1), Some(rawbridge_cv::MS_negative_scan));
        assert_eq!(term(0), None);
    }

    #[test]
    fn user_values_keep_their_text() {
        for t in ["1.0", "007", "1e5", "0.5", "-3", "abc", "true", ""] {
            assert_eq!(classify_exact(t).text(), t);
        }
    }
}
