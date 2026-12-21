//! A reimplementation of the parts of `boost::program_options` that msconvert uses, written from
//! the documented and observed behaviour of the Boost 1.x library linked into pwiz 3.0.26121
//! (Boost Software License 1.0; no Boost code is copied). Behaviour is pinned by the oracle
//! fixtures in `tests/oracle/`.
//!
//! Covered:
//! - `command_line_parser` with `default_style` (long `--name`/`--name=value`, unambiguous long
//!   prefixes via `allow_guessing`, short `-x`, `-xvalue`, `-x value`, sticky short flags `-vz`,
//!   `--` terminator), positional `args`.
//! - `parse_config_file` (`name=value` lines, `#` comments, `[section]` prefixes, exact names).
//! - `store` (first store wins per option name, defaults, scalar options once only) and the
//!   value validators for `string`, `int`, `double`, `bool`, `tribool` and `vector<string>`.
//! - Error message text of `boost::program_options::error::what()`.
//!
//! Value parsing follows the reference build, which is more lenient than `lexical_cast`'s
//! documentation (accepted choices, inferred from oracle cases; values the oracle never
//! exposes are marked so in each function): `int` takes a leading integer and ignores the
//! rest (`1.5` and `1abc` give 1); `double` takes a leading number, hex floats (`0x10` = 16),
//! `inf`/`nan`, and ignores an exponent marker without digits (`1e`); `tribool`
//! (`--singleThreaded`) accepts any text: 0/false/no/off is false, 1/true/yes/on is true,
//! anything else indeterminate.

use crate::cli::options::{ConstValue, OPTIONS, OptSpec, ValueType};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// A stored option value (the `boost::any` inside a `variable_value`).
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Str(String),
    Int(i32),
    Double(f64),
    Bool(bool),
    /// `None` is `boost::indeterminate`.
    Tribool(Option<bool>),
    StrVec(Vec<String>),
}

impl From<ConstValue> for Value {
    fn from(c: ConstValue) -> Self {
        match c {
            ConstValue::Str(s) => Value::Str(s.to_string()),
            ConstValue::Int(i) => Value::Int(i),
            ConstValue::Double(d) => Value::Double(d),
            ConstValue::Bool(b) => Value::Bool(b),
            ConstValue::Tribool(t) => Value::Tribool(t),
        }
    }
}

/// A `boost::program_options::error`; `message` is exactly what `what()` returns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PoError {
    pub message: String,
}

impl PoError {
    fn new(message: impl Into<String>) -> Self {
        PoError {
            message: message.into(),
        }
    }
}

/// Which prefix boost puts in front of option names in error messages: `--` for the command
/// line (`allow_long`), nothing for configuration files.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    CommandLine,
    ConfigFile,
}

impl Source {
    fn prefix(self) -> &'static str {
        match self {
            Source::CommandLine => "--",
            Source::ConfigFile => "",
        }
    }
}

/// One parsed option (`basic_option<char>`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RawOption {
    /// Canonical long name after `finish_option`; empty for positional tokens.
    pub key: String,
    pub value: Vec<String>,
    pub original_tokens: Vec<String>,
    /// Positional token found after `--` (boost marks these with `position_key == INT_MAX`).
    pub after_terminator: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Match {
    None,
    Approximate,
    Full,
}

/// `option_description::match`
fn match_option(spec: &OptSpec, name: &str, approx: bool) -> Match {
    let mut result = Match::None;
    if spec.long == name {
        return Match::Full;
    } else if approx && !spec.extra && spec.long.starts_with(name) {
        result = Match::Approximate;
    }
    if let Some(c) = spec.short {
        let mut short = String::from("-");
        short.push(c);
        if short == name {
            result = Match::Full;
        }
    }
    result
}

/// `options_description::find_nothrow`. An ambiguity is reported through `Err(alternatives)`.
fn find_nothrow(
    table: &'static [OptSpec],
    name: &str,
    approx: bool,
) -> Result<Option<&'static OptSpec>, Vec<&'static str>> {
    let mut found: Option<&'static OptSpec> = None;
    let mut had_full = false;
    let mut approximate: Vec<&'static str> = Vec::new();
    let mut full: Vec<&'static str> = Vec::new();
    for spec in table {
        match match_option(spec, name, approx) {
            Match::None => {}
            Match::Full => {
                full.push(spec.long);
                found = Some(spec);
                had_full = true;
            }
            Match::Approximate => {
                approximate.push(spec.long);
                if !had_full {
                    found = Some(spec);
                }
            }
        }
    }
    if full.len() > 1 {
        return Err(full);
    }
    if full.is_empty() && approximate.len() > 1 {
        return Err(approximate);
    }
    Ok(found)
}

/// `ambiguous_option::substitute_placeholders`; `token` is the original command-line token
/// (boost ignores the option name for unknown and ambiguous options).
fn ambiguous_message(token: &str, alternatives: &[&str], prefix: &str) -> String {
    let set: BTreeSet<&str> = alternatives.iter().copied().collect();
    let alts: Vec<&str> = set.into_iter().collect();
    let mut msg = format!("option '{token}' is ambiguous and matches ");
    if alts.len() > 1 {
        for a in &alts[..alts.len() - 1] {
            msg.push_str(&format!("'{prefix}{a}', "));
        }
        msg.push_str("and ");
    }
    if alternatives.len() > 1 && alts.len() == 1 {
        msg.push_str("different versions of ");
    }
    msg.push_str(&format!("'{prefix}{}'", alts[alts.len() - 1]));
    msg
}

fn unknown_message(token: &str) -> String {
    format!("unrecognised option '{token}'")
}

/// Canonical option display name for errors that carry an option name.
fn canonical(name: &str, source: Source) -> String {
    let stripped = name.trim_start_matches(['-', '/']);
    format!("{}{}", source.prefix(), stripped)
}

/// The kinds of `validation_error` / `invalid_syntax` / `multiple_occurrences` that carry an
/// option name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum NamedError {
    MissingParameter,
    ExtraParameter,
    EmptyAdjacentParameter,
    MultipleOccurrences,
    InvalidBool(String),
    InvalidValue(String),
    AtLeastOneValueRequired,
}

impl NamedError {
    fn render(&self, name: &str, source: Source) -> PoError {
        let opt = canonical(name, source);
        let msg = match self {
            NamedError::MissingParameter => {
                format!("the required argument for option '{opt}' is missing")
            }
            NamedError::ExtraParameter => format!("option '{opt}' does not take any arguments"),
            NamedError::EmptyAdjacentParameter => format!(
                "the argument for option '{opt}' should follow immediately after the equal sign"
            ),
            NamedError::MultipleOccurrences => {
                format!("option '{opt}' cannot be specified more than once")
            }
            NamedError::InvalidBool(v) => {
                let arg = if v.is_empty() {
                    "argument".to_string()
                } else {
                    format!("argument ('{v}')")
                };
                format!(
                    "the {arg} for option '{opt}' is invalid. Valid choices are 'on|off', 'yes|no', '1|0' and 'true|false'"
                )
            }
            NamedError::InvalidValue(v) => {
                let arg = if v.is_empty() {
                    "argument".to_string()
                } else {
                    format!("argument ('{v}')")
                };
                format!("the {arg} for option '{opt}' is invalid")
            }
            NamedError::AtLeastOneValueRequired => {
                format!("option '{opt}' requires at least one argument")
            }
        };
        PoError::new(msg)
    }
}

/// `cmdline::parse_long_option`: `Ok(None)` if the token is not a long option.
fn parse_long(args: &mut Vec<String>) -> Result<Option<Vec<RawOption>>, PoError> {
    let tok = &args[0];
    if tok.len() >= 3 && tok.starts_with("--") {
        let (name, adjacent) = match tok.find('=') {
            Some(p) => {
                let name = tok[2..p].to_string();
                let adjacent = tok[p + 1..].to_string();
                if adjacent.is_empty() {
                    return Err(
                        NamedError::EmptyAdjacentParameter.render(&name, Source::CommandLine)
                    );
                }
                (name, Some(adjacent))
            }
            None => (tok[2..].to_string(), None),
        };
        let opt = RawOption {
            key: name,
            value: adjacent.into_iter().collect(),
            original_tokens: vec![tok.clone()],
            after_terminator: false,
        };
        args.remove(0);
        return Ok(Some(vec![opt]));
    }
    Ok(None)
}

/// `cmdline::parse_short_option`, including sticky grouping (`-vz`).
fn parse_short(table: &'static [OptSpec], args: &mut Vec<String>) -> Option<Vec<RawOption>> {
    let tok = args[0].clone();
    let mut chars = tok.chars();
    let (Some('-'), Some(second)) = (chars.next(), chars.next()) else {
        return None;
    };
    if second == '-' {
        return None;
    }
    let mut result = Vec::new();
    let mut name: String = ['-', second].iter().collect();
    let mut adjacent: String = chars.collect();
    loop {
        // A short name never matches ambiguously; treat an ambiguity like "not found".
        let d = find_nothrow(table, &name, false).ok().flatten();
        if let Some(d) = d
            && d.max_tokens() == 0
            && !adjacent.is_empty()
        {
            result.push(RawOption {
                key: name.clone(),
                ..RawOption::default()
            });
            let mut rest = adjacent.chars();
            let next = rest.next().expect("adjacent is not empty");
            name = ['-', next].iter().collect();
            adjacent = rest.collect();
        } else {
            result.push(RawOption {
                key: name,
                value: if adjacent.is_empty() {
                    vec![]
                } else {
                    vec![adjacent]
                },
                original_tokens: vec![tok],
                after_terminator: false,
            });
            args.remove(0);
            break;
        }
    }
    Some(result)
}

/// `cmdline::parse_terminator`
fn parse_terminator(args: &mut Vec<String>) -> Option<Vec<RawOption>> {
    if args[0] != "--" {
        return None;
    }
    let rest: Vec<RawOption> = args[1..]
        .iter()
        .map(|a| RawOption {
            key: String::new(),
            value: vec![a.clone()],
            original_tokens: vec![a.clone()],
            after_terminator: true,
        })
        .collect();
    args.clear();
    Some(rest)
}

/// Whether some style parser would take `token` as an option (used by `finish_option` to refuse
/// option-looking values).
fn looks_like_option(table: &'static [OptSpec], token: &str) -> bool {
    if token.len() >= 3 && token.starts_with("--") {
        return true;
    }
    let mut probe = vec![token.to_string()];
    if let Some(v) = parse_short(table, &mut probe)
        && !v.is_empty()
    {
        return true;
    }
    false
}

/// `cmdline::finish_option`
fn finish_option(
    table: &'static [OptSpec],
    opt: &mut RawOption,
    other_tokens: &mut Vec<String>,
) -> Result<(), PoError> {
    if opt.key.is_empty() {
        return Ok(());
    }
    let original_for_errors = opt
        .original_tokens
        .first()
        .cloned()
        .unwrap_or_else(|| opt.key.clone());
    let d = match find_nothrow(table, &opt.key, true) {
        Ok(Some(d)) => d,
        Ok(None) => return Err(PoError::new(unknown_message(&original_for_errors))),
        Err(alts) => {
            return Err(PoError::new(ambiguous_message(
                &original_for_errors,
                &alts,
                "--",
            )));
        }
    };
    opt.key = d.long.to_string();
    let min_tokens = d.min_tokens();
    let max_tokens = d.max_tokens();
    let present = opt.value.len() + other_tokens.len();
    if present < min_tokens {
        return Err(NamedError::MissingParameter.render(&opt.key, Source::CommandLine));
    }
    if !opt.value.is_empty() && max_tokens == 0 {
        return Err(NamedError::ExtraParameter.render(&opt.key, Source::CommandLine));
    }
    let mut need = min_tokens.saturating_sub(opt.value.len());
    while !other_tokens.is_empty() && need > 0 {
        need -= 1;
        let next = other_tokens[0].clone();
        // The probe runs parse_long, which throws for `--name=`; boost then reports it against
        // the option being completed (oracle case o_then_long_eq_empty).
        if next.len() >= 3 && next.starts_with("--") && next.find('=') == Some(next.len() - 1) {
            return Err(NamedError::EmptyAdjacentParameter.render(&opt.key, Source::CommandLine));
        }
        if looks_like_option(table, &next) {
            // boost looks up the raw token (dashes included): only short names can match.
            if let Ok(Some(_)) = find_nothrow(table, &next, true) {
                return Err(NamedError::MissingParameter.render(&opt.key, Source::CommandLine));
            }
        }
        opt.value.push(next.clone());
        opt.original_tokens.push(next);
        other_tokens.remove(0);
    }
    Ok(())
}

/// `cmdline::run` for `default_style` with all tokens after the first assigned to the
/// positional `args` option.
pub fn parse_command_line(argv: &[String]) -> Result<Vec<RawOption>, PoError> {
    let table: &'static [OptSpec] = OPTIONS;
    let mut args: Vec<String> = argv.to_vec();
    let mut result: Vec<RawOption> = Vec::new();
    while !args.is_empty() {
        let before = args.len();
        let mut next = parse_long(&mut args)?;
        if next.is_none() && args.len() == before {
            next = parse_short(table, &mut args);
        }
        if next.is_none() && args.len() == before {
            next = parse_terminator(&mut args);
        }
        match next {
            Some(mut opts) if !opts.is_empty() => {
                let last = opts.len() - 1;
                for o in &mut opts[..last] {
                    finish_option(table, o, &mut Vec::new())?;
                }
                finish_option(table, &mut opts[last], &mut args)?;
                result.extend(opts);
            }
            _ => {}
        }
        if args.len() == before {
            let tok = args.remove(0);
            result.push(RawOption {
                key: String::new(),
                value: vec![tok.clone()],
                original_tokens: vec![tok],
                after_terminator: false,
            });
        }
    }
    // Every positional token belongs to `args` (positional_options_description::add("args", -1)).
    for o in &mut result {
        if o.key.is_empty() {
            o.key = "args".to_string();
        }
    }
    Ok(result)
}

/// `parse_config_file(is, od_config)`: exact option names only, `#` starts a comment anywhere
/// on a line, `[section]` sets a `section.` prefix.
pub fn parse_config_file(text: &str) -> Result<Vec<RawOption>, PoError> {
    let mut prefix = String::new();
    let mut result = Vec::new();
    for raw_line in text.split('\n') {
        let mut s = raw_line;
        if let Some(n) = s.find('#') {
            s = &s[..n];
        }
        let s = trim_ws(s);
        if s.is_empty() {
            continue;
        }
        if s.starts_with('[') && s.ends_with(']') && s.len() >= 2 {
            // `[]` leaves an empty prefix whose last char boost reads anyway; the reference
            // build then uses "." (oracle case config_empty_section), so every later option
            // is unrecognised as `.name`.
            prefix = s[1..s.len() - 1].to_string();
            if !prefix.ends_with('.') {
                prefix.push('.');
            }
        } else if let Some(n) = s.find('=') {
            let name = format!("{prefix}{}", trim_ws(&s[..n]));
            let value = trim_ws(&s[n + 1..]).to_string();
            let registered = OPTIONS.iter().any(|o| o.in_config && o.long == name);
            if !registered {
                return Err(PoError::new(unknown_message(&name)));
            }
            result.push(RawOption {
                key: name.clone(),
                value: vec![value.clone()],
                original_tokens: vec![name, value],
                after_terminator: false,
            });
        } else {
            return Err(PoError::new(format!(
                "the options configuration file contains an invalid line '{s}'"
            )));
        }
    }
    Ok(result)
}

/// boost's `trim_ws` for configuration files: strips spaces, tabs, CR and LF.
fn trim_ws(s: &str) -> &str {
    s.trim_matches([' ', '\t', '\r', '\n'])
}

/// A `variables_map` entry.
#[derive(Clone, Debug, PartialEq)]
pub struct VarValue {
    pub value: Option<Value>,
    pub defaulted: bool,
}

/// `variables_map`, including the set of names that later `store` calls must not override.
#[derive(Clone, Debug, Default)]
pub struct VariablesMap {
    pub values: BTreeMap<String, VarValue>,
    finals: HashSet<String>,
}

impl VariablesMap {
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.values.get(name).and_then(|v| v.value.as_ref())
    }

    pub fn contains(&self, name: &str) -> bool {
        self.values.contains_key(name)
    }

    /// `po::store`
    pub fn store(&mut self, options: &[RawOption], source: Source) -> Result<(), PoError> {
        let mut new_final = HashSet::new();
        for opt in options {
            if opt.key.is_empty() || self.finals.contains(&opt.key) {
                continue;
            }
            let spec = crate::cli::options::by_long(&opt.key).expect("canonical option names only");
            let entry = self.values.entry(opt.key.clone()).or_insert(VarValue {
                value: None,
                defaulted: false,
            });
            if entry.defaulted {
                *entry = VarValue {
                    value: None,
                    defaulted: false,
                };
            }
            parse_value(spec, &mut entry.value, &opt.value)
                .map_err(|e| e.render(&opt.key, source))?;
            new_final.insert(opt.key.clone());
        }
        self.finals.extend(new_final);
        for spec in OPTIONS {
            if !self.values.contains_key(spec.long)
                && let Some(d) = spec.default
            {
                self.values.insert(
                    spec.long.to_string(),
                    VarValue {
                        value: Some(d.into()),
                        defaulted: true,
                    },
                );
            }
        }
        Ok(())
    }
}

/// `typed_value::xparse` followed by the matching `validate` overload.
fn parse_value(
    spec: &OptSpec,
    slot: &mut Option<Value>,
    tokens: &[String],
) -> Result<(), NamedError> {
    if tokens.is_empty()
        && let Some(i) = spec.implicit
    {
        *slot = Some(i.into());
        return Ok(());
    }
    if spec.ty == ValueType::StrVec {
        let v = match slot {
            Some(Value::StrVec(v)) => v,
            _ => {
                *slot = Some(Value::StrVec(Vec::new()));
                match slot {
                    Some(Value::StrVec(v)) => v,
                    _ => unreachable!(),
                }
            }
        };
        v.extend(tokens.iter().cloned());
        return Ok(());
    }
    if slot.is_some() {
        return Err(NamedError::MultipleOccurrences);
    }
    let single = |allow_empty: bool| -> Result<String, NamedError> {
        match tokens.len() {
            0 if allow_empty => Ok(String::new()),
            0 => Err(NamedError::AtLeastOneValueRequired),
            1 => Ok(tokens[0].clone()),
            _ => Err(NamedError::InvalidValue(String::new())),
        }
    };
    let value = match spec.ty {
        ValueType::Bool => {
            let s = single(true)?;
            match s.to_ascii_lowercase().as_str() {
                "" | "on" | "yes" | "1" | "true" => Value::Bool(true),
                "off" | "no" | "0" | "false" => Value::Bool(false),
                _ => return Err(NamedError::InvalidBool(s.to_ascii_lowercase())),
            }
        }
        ValueType::Str => Value::Str(single(false)?),
        ValueType::Int => {
            let s = single(false)?;
            Value::Int(lexical_cast_int(&s).ok_or(NamedError::InvalidValue(s))?)
        }
        ValueType::Double => {
            let s = single(false)?;
            Value::Double(lexical_cast_double(&s).ok_or(NamedError::InvalidValue(s))?)
        }
        ValueType::Tribool => {
            let s = single(false)?;
            Value::Tribool(lexical_cast_tribool(&s).ok_or(NamedError::InvalidValue(s))?)
        }
        ValueType::StrVec => unreachable!(),
    };
    *slot = Some(value);
    Ok(())
}

/// `boost::lexical_cast<int>` as built for the reference (oracle cases `truncation_*`,
/// `trunc_value_*`): like `istream >> int` without a check for trailing text. Leading
/// whitespace is skipped, then an optional sign and at least one digit; the value is that
/// leading integer (`1.5`, `1abc`, `1e1` give 1); overflow is an error.
pub(crate) fn lexical_cast_int(s: &str) -> Option<i32> {
    let t = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let b = t.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let digits_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == digits_start {
        return None;
    }
    t[..i].parse::<i32>().ok()
}

/// `boost::lexical_cast<double>` as built for the reference (oracle cases `numpress_*`): like
/// `istream >> double` without a check for trailing text, plus boost's own `inf`/`infinity`/
/// `nan` handling. Leading whitespace is skipped; a hexadecimal float (`0x10`) is accepted; an
/// exponent marker without digits (`1e`) is ignored; at least one mantissa digit is required.
pub(crate) fn lexical_cast_double(s: &str) -> Option<f64> {
    let t = s.trim_start_matches([' ', '\t', '\n', '\r', '\x0b', '\x0c']);
    let (negative, body) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let sign = if negative { -1.0 } else { 1.0 };
    let lower = body.to_ascii_lowercase();
    match lower.as_str() {
        "inf" | "infinity" => return Some(sign * f64::INFINITY),
        "nan" => return Some(f64::NAN),
        _ => {}
    }
    if let Some(hex) = lower.strip_prefix("0x") {
        return parse_hex_float(hex).map(|v| sign * v);
    }
    let b = lower.as_bytes();
    let mut i = 0;
    let mut digits = 0;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
        digits += 1;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        return None;
    }
    let mut end = i;
    if i < b.len() && b[i] == b'e' {
        let mut j = i + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let exp_start = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > exp_start {
            end = j;
        }
    }
    lower[..end].parse::<f64>().ok().map(|v| sign * v)
}

/// Hexadecimal floating point after the `0x`: the longest prefix of hex digits, optional
/// fraction and optional binary exponent `p[+-]digits`.
fn parse_hex_float(hex: &str) -> Option<f64> {
    let b = hex.as_bytes();
    let mut i = 0;
    let mut value = 0.0f64;
    let mut digits = 0;
    while i < b.len() && b[i].is_ascii_hexdigit() {
        value = value * 16.0 + f64::from((b[i] as char).to_digit(16)?);
        i += 1;
        digits += 1;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let mut scale = 1.0 / 16.0;
        while i < b.len() && b[i].is_ascii_hexdigit() {
            value += f64::from((b[i] as char).to_digit(16)?) * scale;
            scale /= 16.0;
            i += 1;
            digits += 1;
        }
    }
    if digits == 0 {
        // "0x" alone: strtod reads the "0"
        return Some(0.0);
    }
    if i < b.len() && b[i] == b'p' {
        let rest = &hex[i + 1..];
        let end = rest
            .char_indices()
            .find(|&(k, c)| !(c.is_ascii_digit() || (k == 0 && (c == '+' || c == '-'))))
            .map(|(k, _)| k)
            .unwrap_or(rest.len());
        if let Ok(e) = rest[..end].parse::<i32>() {
            value *= 2f64.powi(e);
        }
    }
    Some(value)
}

/// `boost::lexical_cast<boost::tribool>` as built for the reference accepts every token (oracle
/// cases `singleThreaded_eq_*`); the stored value only decides whether worker threads are
/// used, which does not change the output. Interpretation here: 0/false/no/off is false,
/// 1/true/yes/on is true, anything else is indeterminate (2 is indeterminate in tribool I/O).
pub(crate) fn lexical_cast_tribool(s: &str) -> Option<Option<bool>> {
    Some(match s.to_ascii_lowercase().as_str() {
        "0" | "false" | "no" | "off" => Some(false),
        "1" | "true" | "yes" | "on" => Some(true),
        _ => None,
    })
}
