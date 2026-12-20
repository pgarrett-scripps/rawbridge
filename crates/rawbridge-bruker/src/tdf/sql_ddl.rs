//! The part of SQLite's SQL this reader needs: column lists of `CREATE TABLE`
//! statements, as stored in `sqlite_master`, and the one view shape read
//! without an SQL engine, `CREATE VIEW v AS SELECT * FROM t`.
//!
//! From a column list it takes each column's name, declared type (for type
//! affinity), `DEFAULT` literal (for rows written before an `ALTER TABLE ADD
//! COLUMN`), and the primary key, which decides the `INTEGER PRIMARY KEY` rowid
//! alias and the stored column order of `WITHOUT ROWID` tables. Constraints are
//! otherwise skipped. Anything it cannot interpret fails closed with
//! [`crate::tdf::ErrorKind::Unsupported`] rather than guessing.

use crate::tdf::{Error, Result, SqlValue};

#[derive(Clone, Debug, PartialEq)]
enum Token {
    /// A bare word, or a quoted identifier (`quoted` true).
    Word {
        text: String,
        quoted: bool,
    },
    /// A `'...'` string literal.
    Str(String),
    /// A numeric literal as written.
    Num(String),
    /// An `X'...'` blob literal, as its hex digits.
    Blob(String),
    Punct(char),
}

impl Token {
    fn is_kw(&self, keyword: &str) -> bool {
        matches!(self, Token::Word { text, quoted: false } if text.eq_ignore_ascii_case(keyword))
    }
    fn is(&self, c: char) -> bool {
        *self == Token::Punct(c)
    }
}

fn unsupported(what: impl std::fmt::Display) -> Error {
    Error::Unsupported(format!("SQLite schema: {what}"))
}

fn tokenize(sql: &str) -> Result<Vec<Token>> {
    let chars: Vec<char> = sql.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0;
    // Quoted text up to `close`, where a doubled `close` is a literal one.
    let quoted = |i: &mut usize, close: char| -> Result<String> {
        let mut out = String::new();
        *i += 1;
        loop {
            match chars.get(*i) {
                None => return Err(unsupported("unterminated quote")),
                Some(&c) if c == close => {
                    if close != ']' && chars.get(*i + 1) == Some(&close) {
                        out.push(close);
                        *i += 2;
                    } else {
                        *i += 1;
                        return Ok(out);
                    }
                }
                Some(&c) => {
                    out.push(c);
                    *i += 1;
                }
            }
        }
    };
    while let Some(&c) = chars.get(i) {
        match c {
            c if c.is_whitespace() => i += 1,
            '-' if chars.get(i + 1) == Some(&'-') => {
                while chars.get(i).is_some_and(|&c| c != '\n') {
                    i += 1;
                }
            }
            '/' if chars.get(i + 1) == Some(&'*') => {
                i += 2;
                while i < chars.len() && !(chars[i] == '*' && chars.get(i + 1) == Some(&'/')) {
                    i += 1;
                }
                i += 2;
            }
            '\'' => tokens.push(Token::Str(quoted(&mut i, '\'')?)),
            '"' => tokens.push(Token::Word {
                text: quoted(&mut i, '"')?,
                quoted: true,
            }),
            '`' => tokens.push(Token::Word {
                text: quoted(&mut i, '`')?,
                quoted: true,
            }),
            '[' => tokens.push(Token::Word {
                text: quoted(&mut i, ']')?,
                quoted: true,
            }),
            'x' | 'X' if chars.get(i + 1) == Some(&'\'') => {
                i += 1;
                tokens.push(Token::Blob(quoted(&mut i, '\'')?));
            }
            c if c.is_ascii_digit()
                || (c == '.' && chars.get(i + 1).is_some_and(char::is_ascii_digit)) =>
            {
                let start = i;
                while let Some(&c) = chars.get(i) {
                    let exponent_sign = (c == '+' || c == '-')
                        && matches!(chars.get(i - 1), Some('e' | 'E'))
                        && !chars[start..i].iter().any(|c| matches!(c, 'x' | 'X'));
                    if c.is_ascii_alphanumeric() || c == '.' || exponent_sign {
                        i += 1;
                    } else {
                        break;
                    }
                }
                tokens.push(Token::Num(chars[start..i].iter().collect()));
            }
            c if c.is_alphanumeric() || c == '_' || c == '$' || !c.is_ascii() => {
                let start = i;
                while chars
                    .get(i)
                    .is_some_and(|&c| c.is_alphanumeric() || c == '_' || c == '$' || !c.is_ascii())
                {
                    i += 1;
                }
                tokens.push(Token::Word {
                    text: chars[start..i].iter().collect(),
                    quoted: false,
                });
            }
            c => {
                tokens.push(Token::Punct(c));
                i += 1;
            }
        }
    }
    Ok(tokens)
}

/// SQLite type affinity, from a column's declared type.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Affinity {
    Integer,
    Text,
    Blob,
    Real,
    Numeric,
}

/// The rules of section 3.1 of <https://www.sqlite.org/datatype3.html>, in order.
fn affinity(declared: &str) -> Affinity {
    let t = declared.to_ascii_uppercase();
    if t.contains("INT") {
        Affinity::Integer
    } else if t.contains("CHAR") || t.contains("CLOB") || t.contains("TEXT") {
        Affinity::Text
    } else if t.contains("BLOB") || t.is_empty() {
        Affinity::Blob
    } else if t.contains("REAL") || t.contains("FLOA") || t.contains("DOUB") {
        Affinity::Real
    } else {
        Affinity::Numeric
    }
}

/// A column's `DEFAULT`, as stored values. `Unsupported` holds an expression
/// this reader does not evaluate; it fails only if a row needs it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Default {
    Value(SqlValue),
    Unsupported(String),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Column {
    pub(crate) name: String,
    pub(crate) affinity: Affinity,
    pub(crate) default: Default,
}

/// What `SELECT *` on a table returns, and how stored records map onto it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct TableDef {
    pub(crate) columns: Vec<Column>,
    /// Column that aliases the rowid (`INTEGER PRIMARY KEY`), rowid tables only.
    pub(crate) rowid_alias: Option<usize>,
    /// For each stored record field, the column it fills. Rowid tables store
    /// columns in order; `WITHOUT ROWID` tables store the key columns first.
    pub(crate) record_order: Vec<usize>,
}

impl Column {
    /// Turn a stored value into what SQLite reads back: REAL columns store
    /// integral values as integers and return them as REAL.
    pub(crate) fn read(&self, value: SqlValue) -> SqlValue {
        match (self.affinity, value) {
            (Affinity::Real, SqlValue::Integer(n)) => SqlValue::Real(n as f64),
            (_, value) => value,
        }
    }
}

/// Whether a `CREATE TABLE` statement ends with the `WITHOUT ROWID` option.
pub(crate) fn without_rowid(sql: &str) -> bool {
    let Ok(tokens) = tokenize(sql) else {
        return sql.to_ascii_uppercase().contains("WITHOUT ROWID");
    };
    let Some(close) = closing_paren(&tokens) else {
        return false;
    };
    tokens[close + 1..]
        .windows(2)
        .any(|w| w[0].is_kw("WITHOUT") && w[1].is_kw("ROWID"))
}

/// Index of the `)` closing the first `(`.
fn closing_paren(tokens: &[Token]) -> Option<usize> {
    let open = tokens.iter().position(|t| t.is('('))?;
    let mut depth = 0usize;
    for (i, token) in tokens.iter().enumerate().skip(open) {
        if token.is('(') {
            depth += 1;
        } else if token.is(')') {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

fn name_of(token: &Token) -> Option<&str> {
    match token {
        Token::Word { text, .. } | Token::Str(text) => Some(text),
        _ => None,
    }
}

const COLUMN_CONSTRAINTS: [&str; 11] = [
    "CONSTRAINT",
    "PRIMARY",
    "NOT",
    "NULL",
    "UNIQUE",
    "CHECK",
    "DEFAULT",
    "COLLATE",
    "REFERENCES",
    "GENERATED",
    "AS",
];
const TABLE_CONSTRAINTS: [&str; 5] = ["CONSTRAINT", "PRIMARY", "UNIQUE", "CHECK", "FOREIGN"];

/// Parse the column list of a `CREATE TABLE` statement.
pub(crate) fn parse_table(sql: &str) -> Result<TableDef> {
    let tokens = tokenize(sql)?;
    if !tokens.first().is_some_and(|t| t.is_kw("CREATE")) {
        return Err(unsupported("table definition is not CREATE TABLE"));
    }
    let close = closing_paren(&tokens).ok_or_else(|| unsupported("table has no column list"))?;
    let open = tokens.iter().position(|t| t.is('(')).unwrap_or(close);
    if tokens[..open].iter().any(|t| t.is_kw("AS")) {
        return Err(unsupported("CREATE TABLE ... AS"));
    }
    let without_rowid = tokens[close + 1..]
        .windows(2)
        .any(|w| w[0].is_kw("WITHOUT") && w[1].is_kw("ROWID"));
    // Split the list at top-level commas.
    let mut items: Vec<&[Token]> = Vec::new();
    let (mut depth, mut start) = (0usize, open + 1);
    for i in open + 1..close {
        match &tokens[i] {
            t if t.is('(') => depth += 1,
            t if t.is(')') => depth = depth.saturating_sub(1),
            t if t.is(',') && depth == 0 => {
                items.push(&tokens[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    items.push(&tokens[start..close]);

    let mut columns = Vec::new();
    let mut declared_types = Vec::new();
    // (column, descending) of a column-level PRIMARY KEY.
    let mut column_pk: Option<(usize, bool)> = None;
    let mut table_pk: Option<Vec<String>> = None;
    let mut in_constraints = false;
    for item in items {
        let Some(first) = item.first() else {
            return Err(unsupported("empty column definition"));
        };
        if in_constraints || TABLE_CONSTRAINTS.iter().any(|k| first.is_kw(k)) {
            in_constraints = true;
            // Table constraints may follow each other without commas.
            for (i, token) in item.iter().enumerate() {
                if token.is_kw("PRIMARY") && item.get(i + 1).is_some_and(|t| t.is_kw("KEY")) {
                    table_pk = Some(key_columns(&item[i + 2..])?);
                }
            }
            continue;
        }
        let name = name_of(first)
            .ok_or_else(|| unsupported("column name is not an identifier"))?
            .to_owned();
        let index = columns.len();
        let mut pos = 1;
        let mut declared = Vec::new();
        let mut sized = false;
        while let Some(token) = item.get(pos) {
            match token {
                Token::Word { text, quoted } => {
                    if !quoted && COLUMN_CONSTRAINTS.iter().any(|k| token.is_kw(k)) {
                        break;
                    }
                    declared.push(text.clone());
                    pos += 1;
                }
                t if t.is('(') => {
                    // Type size, such as CHAR(1) or DECIMAL(10, 2).
                    let end = item[pos..]
                        .iter()
                        .position(|t| t.is(')'))
                        .ok_or_else(|| unsupported("unclosed type size"))?;
                    pos += end + 1;
                    sized = true;
                }
                _ => break,
            }
        }
        let declared = declared.join(" ");
        let mut default = Default::Value(SqlValue::Null);
        let constraints = &item[pos..];
        let mut i = 0;
        while let Some(token) = constraints.get(i) {
            if token.is('(') {
                i += skip_parens(&constraints[i..]);
                continue;
            }
            if token.is_kw("PRIMARY") && constraints.get(i + 1).is_some_and(|t| t.is_kw("KEY")) {
                let desc = constraints.get(i + 2).is_some_and(|t| t.is_kw("DESC"));
                column_pk = Some((index, desc));
            } else if token.is_kw("DEFAULT") {
                let (value, used) = default_value(&constraints[i + 1..]);
                default = value;
                i += 1 + used;
                continue;
            } else if token.is_kw("GENERATED") || token.is_kw("AS") {
                return Err(unsupported(format!("generated column {name}")));
            }
            i += 1;
        }
        // The rowid alias test compares the whole declared type, size included.
        declared_types.push(if sized {
            format!("{declared}(...)")
        } else {
            declared.clone()
        });
        let affinity = affinity(&declared);
        let default = match default {
            Default::Value(value) => apply_affinity(value, affinity),
            other => other,
        };
        columns.push(Column {
            name,
            affinity,
            default,
        });
    }
    if columns.is_empty() {
        return Err(unsupported("table has no columns"));
    }
    let find = |name: &str| {
        columns
            .iter()
            .position(|c| c.name.eq_ignore_ascii_case(name))
            .ok_or_else(|| unsupported(format!("primary key names unknown column {name}")))
    };
    let pk: Vec<usize> = match (&table_pk, column_pk) {
        (Some(names), _) => names.iter().map(|n| find(n)).collect::<Result<_>>()?,
        (None, Some((i, _))) => vec![i],
        (None, None) => Vec::new(),
    };
    if without_rowid {
        if pk.is_empty() {
            return Err(unsupported("WITHOUT ROWID table has no primary key"));
        }
        let mut record_order = Vec::with_capacity(columns.len());
        for &i in &pk {
            if !record_order.contains(&i) {
                record_order.push(i);
            }
        }
        for i in 0..columns.len() {
            if !record_order.contains(&i) {
                record_order.push(i);
            }
        }
        return Ok(TableDef {
            columns,
            rowid_alias: None,
            record_order,
        });
    }
    // https://www.sqlite.org/lang_createtable.html#rowid: exactly "INTEGER",
    // and a column-level "PRIMARY KEY DESC" is not an alias.
    let rowid_alias = match (pk.as_slice(), column_pk) {
        ([_], Some((_, true))) if table_pk.is_none() => None,
        ([i], _) if declared_types[*i].eq_ignore_ascii_case("INTEGER") => Some(*i),
        _ => None,
    };
    Ok(TableDef {
        record_order: (0..columns.len()).collect(),
        columns,
        rowid_alias,
    })
}

/// Length of the balanced `( ... )` group starting at `tokens[0]`.
fn skip_parens(tokens: &[Token]) -> usize {
    let mut depth = 0usize;
    for (i, token) in tokens.iter().enumerate() {
        if token.is('(') {
            depth += 1;
        } else if token.is(')') {
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return i + 1;
            }
        }
    }
    tokens.len()
}

/// Column names of `( a [COLLATE x] [ASC|DESC], b, ... )`.
fn key_columns(tokens: &[Token]) -> Result<Vec<String>> {
    if !tokens.first().is_some_and(|t| t.is('(')) {
        return Err(unsupported("PRIMARY KEY without a column list"));
    }
    let end = skip_parens(tokens);
    let mut names = Vec::new();
    let mut expect_name = true;
    for token in &tokens[1..end.saturating_sub(1)] {
        if token.is(',') {
            expect_name = true;
        } else if expect_name {
            names.push(
                name_of(token)
                    .ok_or_else(|| unsupported("primary key is an expression"))?
                    .to_owned(),
            );
            expect_name = false;
        }
    }
    Ok(names)
}

/// The literal after `DEFAULT` and how many tokens it used.
fn default_value(tokens: &[Token]) -> (Default, usize) {
    let unsupported = |used: usize| {
        let text = tokens[..used.min(tokens.len())]
            .iter()
            .map(|t| format!("{t:?}"))
            .collect::<Vec<_>>()
            .join(" ");
        (Default::Unsupported(text), used)
    };
    let (sign, at) = match tokens.first() {
        Some(t) if t.is('-') => (-1.0, 1),
        Some(t) if t.is('+') => (1.0, 1),
        _ => (1.0, 0),
    };
    match tokens.get(at) {
        Some(Token::Num(text)) => match number(text, sign < 0.0) {
            Some(value) => (Default::Value(value), at + 1),
            None => unsupported(at + 1),
        },
        _ if at == 1 => unsupported(1),
        Some(Token::Str(text)) => (Default::Value(SqlValue::Text(text.clone())), 1),
        Some(Token::Blob(hex)) => match decode_hex(hex) {
            Some(bytes) => (Default::Value(SqlValue::Blob(bytes)), 1),
            None => unsupported(1),
        },
        Some(t) if t.is_kw("NULL") => (Default::Value(SqlValue::Null), 1),
        Some(t) if t.is_kw("TRUE") => (Default::Value(SqlValue::Integer(1)), 1),
        Some(t) if t.is_kw("FALSE") => (Default::Value(SqlValue::Integer(0)), 1),
        Some(t) if t.is('(') => unsupported(skip_parens(tokens)),
        _ => unsupported(1),
    }
}

/// A numeric literal as SQLite reads it: an integer if it has no `.` or
/// exponent and fits in 64 bits, otherwise REAL.
fn number(text: &str, negative: bool) -> Option<SqlValue> {
    if !text.starts_with(|c: char| c.is_ascii_digit() || c == '.') {
        return None;
    }
    if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        let n = u64::from_str_radix(hex, 16).ok()? as i64;
        return Some(SqlValue::Integer(if negative {
            n.wrapping_neg()
        } else {
            n
        }));
    }
    let integral = text.bytes().all(|b| b.is_ascii_digit());
    if integral {
        let signed = if negative {
            format!("-{text}")
        } else {
            text.to_owned()
        };
        if let Ok(n) = signed.parse::<i64>() {
            return Some(SqlValue::Integer(n));
        }
    }
    let x: f64 = text.parse().ok()?;
    Some(SqlValue::Real(if negative { -x } else { x }))
}

fn decode_hex(hex: &str) -> Option<Vec<u8>> {
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect()
}

/// Column affinity applied to a `DEFAULT` literal, as SQLite does when it
/// fills a short row.
fn apply_affinity(value: SqlValue, affinity: Affinity) -> Default {
    // Text converts only when it is a well-formed decimal literal; hex
    // integers are SQL syntax, not numeric text, so '0x10' stays TEXT.
    let numeric = |text: &str| {
        let t = text.trim();
        if t.contains(['x', 'X']) {
            return None;
        }
        match t.strip_prefix('-') {
            Some(rest) => number(rest, true),
            None => number(t.strip_prefix('+').unwrap_or(t), false),
        }
    };
    match (affinity, value) {
        (Affinity::Real, SqlValue::Integer(n)) => Default::Value(SqlValue::Real(n as f64)),
        (Affinity::Real, SqlValue::Text(t)) => match numeric(&t) {
            Some(SqlValue::Integer(n)) => Default::Value(SqlValue::Real(n as f64)),
            Some(v) => Default::Value(v),
            None => Default::Value(SqlValue::Text(t)),
        },
        (Affinity::Integer | Affinity::Numeric, SqlValue::Text(t)) => {
            match numeric(&t).map(integral) {
                Some(v) => Default::Value(v),
                None => Default::Value(SqlValue::Text(t)),
            }
        }
        (Affinity::Integer | Affinity::Numeric, v @ SqlValue::Real(_)) => {
            Default::Value(integral(v))
        }
        (Affinity::Text, SqlValue::Integer(n)) => Default::Value(SqlValue::Text(n.to_string())),
        (Affinity::Text, SqlValue::Real(x)) => {
            Default::Unsupported(format!("REAL default {x} in a TEXT column"))
        }
        (_, value) => Default::Value(value),
    }
}

/// A REAL with an exact 64-bit integer value becomes INTEGER.
fn integral(value: SqlValue) -> SqlValue {
    match value {
        SqlValue::Real(x)
            if x.fract() == 0.0
                && (-9.223_372_036_854_775e18..9.223_372_036_854_775e18).contains(&x) =>
        {
            SqlValue::Integer(x as i64)
        }
        other => other,
    }
}

/// Bruker's `Properties` view, as every timsTOF `analysis.tdf` seen so far
/// defines it (the PXD036134, PXD039066 and PXD070049 fixtures and five local
/// acquisitions): each frame's value of each property, from `FrameProperties`
/// or else the frame's property group.
const BRUKER_PROPERTIES: &str = "CREATE VIEW Properties AS
    SELECT s.Id Frame, pd.Id Property, COALESCE(fp.Value, gp.Value) Value
    FROM Frames s
    JOIN PropertyDefinitions pd
    LEFT JOIN GroupProperties gp ON gp.PropertyGroup=s.PropertyGroup AND gp.Property=pd.Id
    LEFT JOIN FrameProperties fp ON fp.Frame=s.Id AND fp.Property=pd.Id";

/// Tokens with case folded where SQL ignores it, and no trailing `;`.
fn normalized(sql: &str) -> Option<Vec<Token>> {
    let mut tokens = tokenize(sql).ok()?;
    if tokens.last().is_some_and(|t| t.is(';')) {
        tokens.pop();
    }
    Some(
        tokens
            .into_iter()
            .map(|t| match t {
                Token::Word {
                    text,
                    quoted: false,
                } => Token::Word {
                    text: text.to_ascii_lowercase(),
                    quoted: false,
                },
                other => other,
            })
            .collect(),
    )
}

/// Whether a view is Bruker's `Properties` definition, token for token
/// (whitespace, comments and keyword case aside).
pub(crate) fn is_bruker_properties_view(sql: &str) -> bool {
    normalized(sql).is_some_and(|tokens| Some(tokens) == normalized(BRUKER_PROPERTIES))
}

/// Whether an index is a plain `CREATE [UNIQUE] INDEX name ON table (column)`:
/// one column, default collation, ascending, not partial.
pub(crate) fn is_plain_index_on(sql: &str, table: &str, column: &str) -> bool {
    let Some(tokens) = normalized(sql) else {
        return false;
    };
    let Some(on) = tokens.iter().position(|t| t.is_kw("ON")) else {
        return false;
    };
    let named =
        |token: &Token, name: &str| name_of(token).is_some_and(|n| n.eq_ignore_ascii_case(name));
    matches!(&tokens[on + 1..], [t, open, c, close]
        if named(t, table) && open.is('(') && named(c, column) && close.is(')'))
}

/// The table a `CREATE VIEW v AS SELECT * FROM t` view reads, the one view
/// shape served without an SQL engine. Anything else is `Unsupported`.
pub(crate) fn view_source(sql: &str) -> Result<String> {
    let tokens = tokenize(sql)?;
    let as_at = tokens
        .iter()
        .position(|t| t.is_kw("AS"))
        .ok_or_else(|| unsupported("view has no AS"))?;
    // CREATE [TEMP] VIEW [IF NOT EXISTS] [schema.]name AS ...; a column list
    // before AS would rename columns, which is not supported.
    if tokens[..as_at].iter().any(|t| t.is('(')) {
        return Err(unsupported("view with a column list"));
    }
    let mut rest = &tokens[as_at + 1..];
    if rest.last().is_some_and(|t| t.is(';')) {
        rest = &rest[..rest.len() - 1];
    }
    let table = match rest {
        [select, star, from, name]
            if select.is_kw("SELECT") && star.is('*') && from.is_kw("FROM") =>
        {
            name
        }
        [select, star, from, schema, dot, name]
            if select.is_kw("SELECT")
                && star.is('*')
                && from.is_kw("FROM")
                && dot.is('.')
                && name_of(schema).is_some_and(|s| s.eq_ignore_ascii_case("main")) =>
        {
            name
        }
        _ => {
            return Err(unsupported(
                "view needs SQL evaluation; only `SELECT * FROM table` views are read",
            ));
        }
    };
    match table {
        Token::Word { text, .. } => Ok(text.clone()),
        _ => Err(unsupported("view source is not a table name")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(def: &TableDef) -> Vec<&str> {
        def.columns.iter().map(|c| c.name.as_str()).collect()
    }

    #[test]
    fn bruker_frames_table() {
        let def = parse_table(
            "CREATE TABLE Frames (\n    Id INTEGER PRIMARY KEY,\n    Time REAL NOT NULL,\n    \
             Polarity CHAR(1) CHECK (Polarity IN ('+', '-')) NOT NULL,\n    MaxIntensity INTEGER NOT NULL,\n    \
             FOREIGN KEY (MzCalibration) REFERENCES MzCalibration (Id),\n    \
             FOREIGN KEY (TimsCalibration) REFERENCES TimsCalibration (Id)\n)",
        )
        .unwrap();
        assert_eq!(names(&def), ["Id", "Time", "Polarity", "MaxIntensity"]);
        assert_eq!(def.rowid_alias, Some(0));
        assert_eq!(def.columns[1].affinity, Affinity::Real);
        assert_eq!(def.columns[2].affinity, Affinity::Text);
        assert!(!without_rowid(
            "CREATE TABLE Frames (Id INTEGER PRIMARY KEY)"
        ));
    }

    #[test]
    fn without_rowid_stores_the_key_first() {
        let sql = "CREATE TABLE FrameProperties (\n    Frame INTEGER NOT NULL,\n    Property INTEGER NOT NULL,\n    \
                   Value NOT NULL,\n    PRIMARY KEY (Property, Frame),\n    FOREIGN KEY (Frame) REFERENCES Frames (Id)\n    \
                   FOREIGN KEY (Property) REFERENCES PropertyDefinitions (Id)\n) WITHOUT ROWID";
        assert!(without_rowid(sql));
        let def = parse_table(sql).unwrap();
        assert_eq!(names(&def), ["Frame", "Property", "Value"]);
        assert_eq!(def.record_order, [1, 0, 2]);
        assert_eq!(def.rowid_alias, None);
        assert_eq!(def.columns[2].affinity, Affinity::Blob);
        let def =
            parse_table("CREATE TABLE PropertyGroups (\n Id INTEGER PRIMARY KEY\n) WITHOUT ROWID")
                .unwrap();
        assert_eq!(def.record_order, [0]);
    }

    #[test]
    fn rowid_alias_rules() {
        let alias = |sql| parse_table(sql).unwrap().rowid_alias;
        assert_eq!(alias("CREATE TABLE t(a, b INTEGER PRIMARY KEY)"), Some(1));
        assert_eq!(alias("CREATE TABLE t(a integer primary key asc)"), Some(0));
        assert_eq!(alias("CREATE TABLE t(a INTEGER PRIMARY KEY DESC)"), None);
        assert_eq!(
            alias("CREATE TABLE t(a INTEGER, PRIMARY KEY(a DESC))"),
            Some(0)
        );
        assert_eq!(alias("CREATE TABLE t(a INT PRIMARY KEY)"), None);
        // SQLite compares the whole declared type, size included, with "INTEGER".
        assert_eq!(alias("CREATE TABLE t(Id INTEGER(10) PRIMARY KEY, x)"), None);
        assert_eq!(
            alias("CREATE TABLE t(Id INTEGER (10), PRIMARY KEY(Id))"),
            None
        );
        assert_eq!(alias("CREATE TABLE t(a TEXT PRIMARY KEY)"), None);
        assert_eq!(
            alias("CREATE TABLE t(a INTEGER, b, PRIMARY KEY(a, b))"),
            None
        );
    }

    #[test]
    fn quoting_comments_and_defaults() {
        let def = parse_table(
            "CREATE TABLE \"quoted\"\"table\" ( -- comment, with comma\n \"a\"\"b\" TEXT DEFAULT 'x''y', \
             [c d] REAL DEFAULT 25.548975152547968, `e` INTEGER DEFAULT -3, f DEFAULT X'0aFF', \
             g INTEGER DEFAULT '12', h REAL DEFAULT 2, /* x */ i DEFAULT (1 + 2), j DEFAULT NULL)",
        )
        .unwrap();
        assert_eq!(names(&def), ["a\"b", "c d", "e", "f", "g", "h", "i", "j"]);
        let d: Vec<_> = def.columns.iter().map(|c| c.default.clone()).collect();
        assert_eq!(d[0], Default::Value(SqlValue::Text("x'y".into())));
        assert_eq!(d[1], Default::Value(SqlValue::Real(25.548975152547968)));
        assert_eq!(d[2], Default::Value(SqlValue::Integer(-3)));
        assert_eq!(d[3], Default::Value(SqlValue::Blob(vec![0x0a, 0xff])));
        assert_eq!(d[4], Default::Value(SqlValue::Integer(12)));
        assert_eq!(d[5], Default::Value(SqlValue::Real(2.0)));
        assert!(matches!(d[6], Default::Unsupported(_)));
        assert_eq!(d[7], Default::Value(SqlValue::Null));
    }

    #[test]
    fn text_defaults_convert_only_when_decimal() {
        // Checked against python3's sqlite3 (SQLite 3.45): ALTER TABLE ADD COLUMN
        // defaults read back from a short row.
        let def = parse_table(
            "CREATE TABLE t(a, b INTEGER DEFAULT '12', c INTEGER DEFAULT '0x10', \
             d INTEGER DEFAULT ' 7 ', e NUMERIC DEFAULT '1.0', f REAL DEFAULT 3, \
             g NUMERIC DEFAULT '0X1F', h REAL DEFAULT '0x10')",
        )
        .unwrap();
        let d: Vec<_> = def.columns.iter().map(|c| c.default.clone()).collect();
        assert_eq!(d[1], Default::Value(SqlValue::Integer(12)));
        assert_eq!(d[2], Default::Value(SqlValue::Text("0x10".into())));
        assert_eq!(d[3], Default::Value(SqlValue::Integer(7)));
        assert_eq!(d[4], Default::Value(SqlValue::Integer(1)));
        assert_eq!(d[5], Default::Value(SqlValue::Real(3.0)));
        assert_eq!(d[6], Default::Value(SqlValue::Text("0X1F".into())));
        assert_eq!(d[7], Default::Value(SqlValue::Text("0x10".into())));
    }

    #[test]
    fn unsupported_shapes_fail_closed() {
        assert!(parse_table("CREATE TABLE t(a, b AS (a + 1))").is_err());
        assert!(parse_table("CREATE TABLE t(a, b GENERATED ALWAYS AS (a) STORED)").is_err());
        assert!(parse_table("CREATE TABLE t(a").is_err());
        assert!(parse_table("CREATE TABLE t(a, 'b)").is_err());
        assert!(parse_table("CREATE TABLE t(a) WITHOUT ROWID").is_err());
    }

    #[test]
    fn views() {
        assert_eq!(
            view_source("CREATE VIEW Frames AS SELECT * FROM FrameSource").unwrap(),
            "FrameSource"
        );
        assert_eq!(
            view_source("create view v as select * from main.\"t x\";").unwrap(),
            "t x"
        );
        for sql in [
            "CREATE VIEW Oversized AS SELECT zeroblob(2048) AS Data",
            "CREATE VIEW v(a) AS SELECT * FROM t",
            "CREATE VIEW v AS SELECT * FROM t WHERE x",
            "CREATE VIEW v AS SELECT a FROM t",
        ] {
            let error = view_source(sql).unwrap_err();
            assert_eq!(error.kind(), crate::tdf::ErrorKind::Unsupported, "{sql}");
        }
    }

    #[test]
    fn bruker_properties_view_is_recognised_exactly() {
        assert!(is_bruker_properties_view(BRUKER_PROPERTIES));
        let flat = BRUKER_PROPERTIES
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        assert!(is_bruker_properties_view(&format!(
            "{};",
            flat.to_lowercase()
                .replace("properties as", "Properties AS")
        )));
        assert!(!is_bruker_properties_view(&BRUKER_PROPERTIES.replace(
            "COALESCE(fp.Value, gp.Value)",
            "COALESCE(gp.Value, fp.Value)"
        )));
        assert!(!is_bruker_properties_view(
            &BRUKER_PROPERTIES.replace("LEFT JOIN FrameProperties", "JOIN FrameProperties")
        ));
        assert!(is_plain_index_on(
            "CREATE UNIQUE INDEX PropertyDefinitionsIndex ON PropertyDefinitions (PermanentName)",
            "PropertyDefinitions",
            "PermanentName"
        ));
        assert!(!is_plain_index_on(
            "CREATE INDEX i ON PropertyDefinitions (PermanentName DESC)",
            "PropertyDefinitions",
            "PermanentName"
        ));
    }

    #[test]
    fn tokenizer_never_panics_on_odd_input() {
        for sql in [
            "",
            "(",
            ")",
            "'",
            "\"",
            "[",
            "x'",
            "1e",
            "1e+",
            ".",
            "/*",
            "--",
            "CREATE TABLE t(a,,)",
            "CREATE TABLE t()",
        ] {
            let _ = parse_table(sql);
            let _ = view_source(sql);
            let _ = without_rowid(sql);
        }
    }
}
