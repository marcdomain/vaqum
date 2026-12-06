//! The awk-style programs `vaqum fields` runs.
//!
//! Two forms:
//!
//! * rules, like awk: `[pattern] [{ action; action }]`, separated by `;`
//!   or newlines. A pattern alone prints matching lines; an action alone
//!   runs on every line. Actions: `print [expr, ...]`, `printf fmt, ...`,
//!   `next`.
//! * a summary: `sum($3), avg($3) by $2 where $4 == "paid"`, with `count`,
//!   `sum`, `avg`, `min`, `max`, `first`, `last` and `distinct`.
//!
//! Expressions: `$1`, `$NF`, `$(NF-1)`, `$name` / `$"unit price"` (with
//! `--header`), `NF`, `NR`, `FNR`, `FILENAME`, numbers, `"strings"`,
//! `/regex/` (matches the line), `+ - * / % ^`, comparisons, `~ !~`,
//! `&& || !`, concatenation by juxtaposition (`$1 "-" $2`), and the
//! functions `length tolower toupper substr index int abs trim sprintf`.
//! Like awk, values compare as numbers when both look numeric.

use std::collections::{HashMap, HashSet};
use std::io::Write;

use anyhow::{Context, Result, anyhow, bail};
use regex::Regex;

// ---------------------------------------------------------------------
// Values
// ---------------------------------------------------------------------

#[derive(Clone, Debug)]
pub enum Val {
    Num(f64),
    Str(String),
    /// Input text (a field or the line): a number when it looks like one.
    StrNum(String),
}

impl Val {
    fn looks_numeric(s: &str) -> Option<f64> {
        let t = s.trim();
        if t.is_empty() {
            return None;
        }
        // Rust parses "inf"/"nan"; awk input doesn't treat them as numbers.
        if t.chars()
            .any(|c| c.is_ascii_alphabetic() && c != 'e' && c != 'E')
        {
            return None;
        }
        t.parse::<f64>().ok()
    }

    fn numeric(&self) -> Option<f64> {
        match self {
            Val::Num(n) => Some(*n),
            Val::StrNum(s) => Self::looks_numeric(s),
            Val::Str(_) => None,
        }
    }

    pub fn num(&self) -> f64 {
        match self {
            Val::Num(n) => *n,
            Val::Str(s) | Val::StrNum(s) => leading_number(s),
        }
    }

    pub fn text(&self) -> String {
        match self {
            Val::Num(n) => format_num(*n),
            Val::Str(s) | Val::StrNum(s) => s.clone(),
        }
    }

    fn truthy(&self) -> bool {
        match self {
            Val::Num(n) => *n != 0.0,
            Val::Str(s) => !s.is_empty(),
            Val::StrNum(s) => match Self::looks_numeric(s) {
                Some(n) => n != 0.0,
                None => !s.is_empty(),
            },
        }
    }

    fn to_json(&self) -> serde_json::Value {
        match self.numeric() {
            Some(n) if n.is_finite() => {
                if n.fract() == 0.0 && n.abs() < 9.0e15 {
                    serde_json::Value::from(n as i64)
                } else {
                    serde_json::Value::from(n)
                }
            }
            _ => serde_json::Value::String(self.text()),
        }
    }
}

fn compare(a: &Val, b: &Val) -> std::cmp::Ordering {
    match (a.numeric(), b.numeric()) {
        (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
        _ => a.text().cmp(&b.text()),
    }
}

/// awk's string-to-number: the longest numeric prefix, else 0.
fn leading_number(s: &str) -> f64 {
    let t = s.trim_start();
    let b = t.as_bytes();
    let mut end = 0;
    if end < b.len() && (b[end] == b'+' || b[end] == b'-') {
        end += 1;
    }
    let digits_start = end;
    while end < b.len() && b[end].is_ascii_digit() {
        end += 1;
    }
    if end < b.len() && b[end] == b'.' {
        end += 1;
        while end < b.len() && b[end].is_ascii_digit() {
            end += 1;
        }
    }
    if end == digits_start || (end == digits_start + 1 && b[digits_start] == b'.') {
        return 0.0;
    }
    if end < b.len() && (b[end] == b'e' || b[end] == b'E') {
        let mut e = end + 1;
        if e < b.len() && (b[e] == b'+' || b[e] == b'-') {
            e += 1;
        }
        if e < b.len() && b[e].is_ascii_digit() {
            while e < b.len() && b[e].is_ascii_digit() {
                e += 1;
            }
            end = e;
        }
    }
    t[..end].parse().unwrap_or(0.0)
}

/// Numbers print like awk's default (`%.6g`), integers without a point.
pub fn format_num(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e16 {
        return format!("{}", n as i64);
    }
    format_g(n, 6, false)
}

fn format_g(n: f64, prec: usize, upper: bool) -> String {
    if !n.is_finite() {
        return if n.is_nan() {
            "nan".into()
        } else if n > 0.0 {
            "inf".into()
        } else {
            "-inf".into()
        };
    }
    let p = prec.max(1);
    if n == 0.0 {
        return "0".into();
    }
    let exp = n.abs().log10().floor() as i32;

    if exp < -4 || exp >= p as i32 {
        format_e(n, p - 1, upper, true)
    } else {
        let decimals = (p as i32 - 1 - exp).max(0) as usize;
        trim_zeros(format!("{n:.decimals$}"))
    }
}

fn trim_zeros(s: String) -> String {
    if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    }
}

/// C-style `%e`: `1.500000e+03`.
fn format_e(n: f64, decimals: usize, upper: bool, trim: bool) -> String {
    let raw = format!("{n:.decimals$e}");
    let (mant, exp) = raw.split_once('e').unwrap_or((&raw, "0"));
    let mant = if trim {
        trim_zeros(mant.to_string())
    } else {
        mant.to_string()
    };
    let exp: i32 = exp.parse().unwrap_or(0);
    let sign = if exp < 0 { '-' } else { '+' };
    let e = if upper { 'E' } else { 'e' };
    format!("{mant}{e}{sign}{:02}", exp.abs())
}

/// Widths and precisions past this are clamped, so a typo like
/// `%99999999999d` can't allocate gigabytes.
const MAX_PAD: usize = 4096;

/// printf-style formatting: `%s %d %i %f %e %g %x %o %c %%` with flags
/// `-+ 0#`, width and precision (`*` takes them from the arguments).
pub fn sprintf(fmt: &str, args: &[Val]) -> String {
    let mut out = String::new();
    let chars: Vec<char> = fmt.chars().collect();
    let mut i = 0;
    let mut next = 0;
    let take = |next: &mut usize| -> Val {
        let v = args.get(*next).cloned().unwrap_or(Val::Str(String::new()));
        *next += 1;
        v
    };
    while i < chars.len() {
        let c = chars[i];
        if c != '%' {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        if i < chars.len() && chars[i] == '%' {
            out.push('%');
            i += 1;
            continue;
        }
        let (mut left, mut plus, mut zero, mut space) = (false, false, false, false);
        while i < chars.len() && "-+ 0#".contains(chars[i]) {
            match chars[i] {
                '-' => left = true,
                '+' => plus = true,
                '0' => zero = true,
                ' ' => space = true,
                _ => {}
            }
            i += 1;
        }
        let mut width = 0usize;
        if i < chars.len() && chars[i] == '*' {
            let w = take(&mut next).num() as i64;
            if w < 0 {
                left = true;
            }
            width = (w.unsigned_abs() as usize).min(MAX_PAD);
            i += 1;
        } else {
            while i < chars.len() && chars[i].is_ascii_digit() {
                width = (width * 10 + chars[i].to_digit(10).unwrap() as usize).min(MAX_PAD);
                i += 1;
            }
        }
        let mut prec: Option<usize> = None;
        if i < chars.len() && chars[i] == '.' {
            i += 1;
            if i < chars.len() && chars[i] == '*' {
                prec = Some((take(&mut next).num().max(0.0) as usize).min(MAX_PAD));
                i += 1;
            } else {
                let mut p = 0;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    p = (p * 10 + chars[i].to_digit(10).unwrap() as usize).min(MAX_PAD);
                    i += 1;
                }
                prec = Some(p);
            }
        }
        let Some(&conv) = chars.get(i) else {
            out.push('%');
            break;
        };
        i += 1;
        let signed = |s: String, neg: bool| -> String {
            if neg {
                format!("-{s}")
            } else if plus {
                format!("+{s}")
            } else if space {
                format!(" {s}")
            } else {
                s
            }
        };
        let (body, numeric) = match conv {
            'd' | 'i' | 'u' => {
                let n = take(&mut next).num().trunc();
                let mut digits = format!("{}", (n.abs()) as u64);
                if let Some(p) = prec {
                    while digits.len() < p {
                        digits.insert(0, '0');
                    }
                }
                (signed(digits, n < 0.0), true)
            }
            'f' | 'F' => {
                let n = take(&mut next).num();
                let p = prec.unwrap_or(6);
                (signed(format!("{:.p$}", n.abs()), n < 0.0), true)
            }
            'e' | 'E' => {
                let n = take(&mut next).num();
                (
                    signed(
                        format_e(n.abs(), prec.unwrap_or(6), conv == 'E', false),
                        n < 0.0,
                    ),
                    true,
                )
            }
            'g' | 'G' => {
                let n = take(&mut next).num();
                (
                    signed(format_g(n.abs(), prec.unwrap_or(6), conv == 'G'), n < 0.0),
                    true,
                )
            }
            'x' | 'X' | 'o' => {
                let n = take(&mut next).num().trunc() as i64;
                let s = match conv {
                    'x' => format!("{n:x}"),
                    'X' => format!("{n:X}"),
                    _ => format!("{n:o}"),
                };
                (s, true)
            }
            'c' => {
                let v = take(&mut next);
                let s = match &v {
                    Val::Num(n) => char::from_u32(*n as u32)
                        .map(String::from)
                        .unwrap_or_default(),
                    _ => v
                        .text()
                        .chars()
                        .next()
                        .map(String::from)
                        .unwrap_or_default(),
                };
                (s, false)
            }
            's' => {
                let mut s = take(&mut next).text();
                if let Some(p) = prec {
                    s = s.chars().take(p).collect();
                }
                (s, false)
            }
            other => {
                out.push('%');
                out.push(other);
                continue;
            }
        };
        let len = body.chars().count();
        if len >= width {
            out.push_str(&body);
        } else if left {
            out.push_str(&body);
            out.push_str(&" ".repeat(width - len));
        } else if zero && numeric {
            let (sign, digits) = match body.chars().next() {
                Some(s @ ('-' | '+' | ' ')) => (s.to_string(), body[1..].to_string()),
                _ => (String::new(), body.clone()),
            };
            out.push_str(&sign);
            out.push_str(&"0".repeat(width - len));
            out.push_str(&digits);
        } else {
            out.push_str(&" ".repeat(width - len));
            out.push_str(&body);
        }
    }
    out
}

// ---------------------------------------------------------------------
// Lexer
// ---------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Str(String),
    Regex(String),
    Ident(String),
    Dollar,
    Op(&'static str),
    Semi,
    End,
}

#[derive(Clone, Debug)]
struct Token {
    tok: Tok,
    start: usize,
    end: usize,
}

const OPS: [&str; 26] = [
    "&&", "||", "==", "!=", "<=", ">=", "!~", "<", ">", "~", "!", "+", "-", "*", "/", "%", "^",
    "(", ")", "{", "}", ",", "?", ":", "=", "$",
];

fn lex(src: &str) -> Result<Vec<Token>> {
    let b = src.as_bytes();
    let mut toks: Vec<Token> = Vec::new();
    let mut i = 0;
    let operand_end = |toks: &[Token]| {
        matches!(
            toks.last().map(|t| &t.tok),
            Some(Tok::Num(_) | Tok::Str(_) | Tok::Ident(_) | Tok::Regex(_) | Tok::Op(")"))
        )
    };
    while i < b.len() {
        let c = b[i] as char;
        let start = i;
        if c == ' ' || c == '\t' || c == '\r' {
            i += 1;
            continue;
        }
        if c == '#' {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if c == '\n' || c == ';' {
            toks.push(Token {
                tok: Tok::Semi,
                start,
                end: i + 1,
            });
            i += 1;
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && b.get(i + 1).is_some_and(|d| d.is_ascii_digit())) {
            while i < b.len() && (b[i].is_ascii_digit() || b[i] == b'.') {
                i += 1;
            }
            if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
                let mut j = i + 1;
                if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
                    j += 1;
                }
                if j < b.len() && b[j].is_ascii_digit() {
                    while j < b.len() && b[j].is_ascii_digit() {
                        j += 1;
                    }
                    i = j;
                }
            }
            let text = &src[start..i];
            let n: f64 = text.parse().map_err(|_| anyhow!("bad number '{text}'"))?;
            toks.push(Token {
                tok: Tok::Num(n),
                start,
                end: i,
            });
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            toks.push(Token {
                tok: Tok::Ident(src[start..i].to_string()),
                start,
                end: i,
            });
            continue;
        }
        if c == '"' {
            i += 1;
            let mut s = String::new();
            let mut chars = src[i..].char_indices();
            let mut closed = false;
            while let Some((off, ch)) = chars.next() {
                match ch {
                    '"' => {
                        i += off + 1;
                        closed = true;
                        break;
                    }
                    '\\' => match chars.next() {
                        Some((_, 'n')) => s.push('\n'),
                        Some((_, 't')) => s.push('\t'),
                        Some((_, 'r')) => s.push('\r'),
                        Some((_, o)) => s.push(o),
                        None => break,
                    },
                    o => s.push(o),
                }
            }
            if !closed {
                bail!("unterminated string starting at column {}", start + 1);
            }
            toks.push(Token {
                tok: Tok::Str(s),
                start,
                end: i,
            });
            continue;
        }
        if c == '/' && !operand_end(&toks) {
            i += 1;
            let mut s = String::new();
            let mut closed = false;
            let mut chars = src[i..].char_indices();
            while let Some((off, ch)) = chars.next() {
                match ch {
                    '/' => {
                        i += off + 1;
                        closed = true;
                        break;
                    }
                    '\\' => match chars.next() {
                        Some((_, '/')) => s.push('/'),
                        Some((_, o)) => {
                            s.push('\\');
                            s.push(o);
                        }
                        None => break,
                    },
                    o => s.push(o),
                }
            }
            if !closed {
                bail!("unterminated /regex/ starting at column {}", start + 1);
            }
            toks.push(Token {
                tok: Tok::Regex(s),
                start,
                end: i,
            });
            continue;
        }
        let op = OPS
            .iter()
            .find(|op| src[i..].starts_with(**op))
            .ok_or_else(|| anyhow!("unexpected '{c}' at column {}", i + 1))?;
        i += op.len();
        let tok = if *op == "$" { Tok::Dollar } else { Tok::Op(op) };
        toks.push(Token { tok, start, end: i });
    }
    toks.push(Token {
        tok: Tok::End,
        start: src.len(),
        end: src.len(),
    });
    Ok(toks)
}

// ---------------------------------------------------------------------
// Syntax tree
// ---------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq)]
enum Var {
    Nf,
    Nr,
    Fnr,
    Filename,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Func {
    Length,
    ToLower,
    ToUpper,
    Substr,
    Index,
    Int,
    Abs,
    Trim,
    Sprintf,
}

#[derive(Debug)]
enum MatchRhs {
    Static(Regex),
    Dynamic(Box<Expr>),
}

#[derive(Debug)]
enum Expr {
    Num(f64),
    Str(String),
    Field(Box<Expr>),
    Named(String),
    Var(Var),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    Bin(&'static str, Box<Expr>, Box<Expr>),
    And(Box<Expr>, Box<Expr>),
    Or(Box<Expr>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    Match(Box<Expr>, MatchRhs, bool),
    Concat(Box<Expr>, Box<Expr>),
    Call(Func, Vec<Expr>),
    /// Columns a..=b (b = None: through the last), from the `2-` shorthand.
    FieldRange(usize, Option<usize>),
}

/// An expression plus the text it was written as (for column titles).
#[derive(Debug)]
struct Labeled {
    expr: Expr,
    label: String,
}

#[derive(Debug)]
enum Action {
    Print(Vec<Labeled>),
    Printf(Vec<Expr>),
    Next,
}

#[derive(Debug)]
struct Rule {
    pattern: Option<Expr>,
    actions: Option<Vec<Action>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum AggFn {
    Count,
    Sum,
    Avg,
    Min,
    Max,
    First,
    Last,
    Distinct,
}

#[derive(Debug)]
struct AggItem {
    func: AggFn,
    arg: Option<Expr>,
    label: String,
}

#[derive(Debug)]
struct Summary {
    items: Vec<AggItem>,
    by: Vec<Labeled>,
    filter: Option<Expr>,
}

#[derive(Debug)]
enum Body {
    Rules(Vec<Rule>),
    Summary(Summary),
}

/// A parsed `fields` program.
#[derive(Debug)]
pub struct Program {
    body: Body,
    uses_names: bool,
}

/// One column in the `fields 1,3` / `fields name,amount` shorthand.
pub enum Column {
    Index(usize),
    Range(usize, Option<usize>),
    Name(String),
}

/// A `--where` condition.
pub struct Filter {
    expr: Expr,
    uses_names: bool,
}

impl Filter {
    pub fn parse(src: &str) -> Result<Self> {
        let toks = lex(src)?;
        let mut p = P {
            src,
            toks,
            pos: 0,
            uses_names: false,
        };
        let expr = p.expr()?;
        if !matches!(p.peek(), Tok::End) {
            return Err(p.unexpected("the end of the condition"));
        }
        Ok(Filter {
            expr,
            uses_names: p.uses_names,
        })
    }

    pub fn uses_names(&self) -> bool {
        self.uses_names
    }
}

impl Program {
    /// The column-picking shorthand: `1,3`, `2-`, `1-3`, `name,amount`.
    /// `None` when `src` isn't one (it's then parsed as a program).
    pub fn columns_shorthand(src: &str) -> Option<Vec<Column>> {
        let mut cols = Vec::new();
        for part in src.split(',') {
            let p = part.trim();
            let p = p.strip_prefix('$').unwrap_or(p);
            if p.is_empty() {
                return None;
            }
            if let Some((a, b)) = p.split_once('-') {
                let a: usize = a.trim().parse().ok().filter(|n| *n > 0)?;
                let b = b.trim().strip_prefix('$').unwrap_or(b.trim());
                let b = if b.is_empty() {
                    None
                } else {
                    Some(b.parse().ok().filter(|n| *n >= a)?)
                };
                cols.push(Column::Range(a, b));
            } else if let Ok(n) = p.parse::<usize>() {
                cols.push(Column::Index(n));
            } else if p
                .chars()
                .next()
                .is_some_and(|c| c.is_alphabetic() || c == '_')
                && p.chars().all(|c| c.is_alphanumeric() || " _.-".contains(c))
                && var(p).is_none()
                && !["print", "printf", "next", "BEGIN", "END"].contains(&p)
            {
                cols.push(Column::Name(p.to_string()));
            } else {
                return None;
            }
        }
        Some(cols)
    }

    /// A program printing the given columns.
    pub fn columns(cols: Vec<Column>) -> Self {
        let mut uses_names = false;
        let items = cols
            .into_iter()
            .map(|c| match c {
                Column::Index(n) => Labeled {
                    expr: Expr::Field(Box::new(Expr::Num(n as f64))),
                    label: format!("${n}"),
                },
                Column::Range(a, b) => Labeled {
                    expr: Expr::FieldRange(a, b),
                    label: match b {
                        Some(b) => format!("${a}-{b}"),
                        None => format!("${a}-"),
                    },
                },
                Column::Name(n) => {
                    uses_names = true;
                    Labeled {
                        expr: Expr::Named(n.clone()),
                        label: n,
                    }
                }
            })
            .collect();
        Program {
            body: Body::Rules(vec![Rule {
                pattern: None,
                actions: Some(vec![Action::Print(items)]),
            }]),
            uses_names,
        }
    }

    pub fn parse(src: &str) -> Result<Self> {
        let toks = lex(src)?;
        let mut p = P {
            src,
            toks,
            pos: 0,
            uses_names: false,
        };
        let body = p.program()?;
        Ok(Program {
            body,
            uses_names: p.uses_names,
        })
    }

    pub fn is_summary(&self) -> bool {
        matches!(self.body, Body::Summary(_))
    }

    /// Whether the program names columns (`$price`), which needs `--header`.
    pub fn uses_names(&self) -> bool {
        self.uses_names
    }

    pub fn uses_printf(&self) -> bool {
        match &self.body {
            Body::Rules(rules) => rules.iter().any(|r| {
                r.actions
                    .as_ref()
                    .is_some_and(|a| a.iter().any(|a| matches!(a, Action::Printf(_))))
            }),
            Body::Summary(_) => false,
        }
    }

    /// Column titles when every print has the same shape (one print
    /// statement), else `None`.
    fn print_labels(&self) -> Option<Vec<String>> {
        let Body::Rules(rules) = &self.body else {
            return None;
        };
        let mut prints = rules.iter().flat_map(|r| match &r.actions {
            None => vec![None],
            Some(acts) => acts
                .iter()
                .filter_map(|a| match a {
                    Action::Print(items) => Some(Some(items)),
                    _ => None,
                })
                .collect(),
        });
        let first = prints.next()?;
        if prints.next().is_some() {
            return None;
        }
        Some(match first {
            None => vec!["$0".to_string()],
            Some(items) if items.is_empty() => vec!["$0".to_string()],
            Some(items) => items.iter().map(|l| l.label.clone()).collect(),
        })
    }
}

struct P<'a> {
    src: &'a str,
    toks: Vec<Token>,
    pos: usize,
    uses_names: bool,
}

const AGG_NAMES: [&str; 8] = [
    "count", "sum", "avg", "min", "max", "first", "last", "distinct",
];

impl P<'_> {
    fn peek(&self) -> &Tok {
        &self.toks[self.pos].tok
    }

    fn peek_at(&self, k: usize) -> &Tok {
        &self.toks[(self.pos + k).min(self.toks.len() - 1)].tok
    }

    fn bump(&mut self) -> Token {
        let t = self.toks[self.pos].clone();
        if self.pos < self.toks.len() - 1 {
            self.pos += 1;
        }
        t
    }

    fn is_op(&self, op: &str) -> bool {
        matches!(self.peek(), Tok::Op(o) if *o == op)
    }

    fn is_ident(&self, name: &str) -> bool {
        matches!(self.peek(), Tok::Ident(n) if n == name)
    }

    fn expect_op(&mut self, op: &str) -> Result<()> {
        if self.is_op(op) {
            self.bump();
            Ok(())
        } else {
            Err(self.unexpected(&format!("'{op}'")))
        }
    }

    fn unexpected(&self, wanted: &str) -> anyhow::Error {
        let t = &self.toks[self.pos];
        let found = match &t.tok {
            Tok::End => "the end of the program".to_string(),
            Tok::Semi => "';'".to_string(),
            _ => format!("'{}'", &self.src[t.start..t.end]),
        };
        anyhow!(
            "expected {wanted} but found {found} (column {})",
            t.start + 1
        )
    }

    fn skip_semis(&mut self) {
        while matches!(self.peek(), Tok::Semi) {
            self.bump();
        }
    }

    fn program(&mut self) -> Result<Body> {
        self.skip_semis();
        if matches!(self.peek(), Tok::End) {
            bail!("the program is empty");
        }
        if let Tok::Ident(name) = self.peek() {
            if name == "BEGIN" || name == "END" {
                bail!(
                    "BEGIN/END blocks aren't supported; for totals use a summary like 'sum($3)' or 'count() by $1'"
                );
            }
            if AGG_NAMES.contains(&name.as_str()) && matches!(self.peek_at(1), Tok::Op("(")) {
                return Ok(Body::Summary(self.summary()?));
            }
        }
        let mut rules = Vec::new();
        loop {
            self.skip_semis();
            if matches!(self.peek(), Tok::End) {
                break;
            }
            rules.push(self.rule()?);
            // Like awk, a rule may follow a closing '}' directly.
            let after_block = matches!(self.toks[self.pos - 1].tok, Tok::Op("}"));
            match self.peek() {
                Tok::Semi | Tok::End => {}
                _ if after_block => {}
                _ => return Err(self.unexpected("';' or the end of the program")),
            }
        }
        Ok(Body::Rules(rules))
    }

    fn rule(&mut self) -> Result<Rule> {
        let pattern = if self.is_op("{") {
            None
        } else {
            Some(self.expr()?)
        };
        let actions = if self.is_op("{") {
            self.bump();
            let acts = self.actions()?;
            self.expect_op("}")?;
            Some(acts)
        } else {
            None
        };
        Ok(Rule { pattern, actions })
    }

    fn actions(&mut self) -> Result<Vec<Action>> {
        let mut acts = Vec::new();
        loop {
            self.skip_semis();
            if self.is_op("}") {
                return Ok(acts);
            }
            acts.push(self.action()?);
            match self.peek() {
                Tok::Semi => {}
                Tok::Op("}") => {}
                _ => return Err(self.unexpected("';' or '}'")),
            }
        }
    }

    fn action(&mut self) -> Result<Action> {
        let Tok::Ident(word) = self.peek().clone() else {
            return Err(self.unexpected("print, printf or next"));
        };
        match word.as_str() {
            "print" => {
                self.bump();
                Ok(Action::Print(self.print_args()?))
            }
            "printf" => {
                self.bump();
                let args: Vec<Expr> = self.print_args()?.into_iter().map(|l| l.expr).collect();
                if args.is_empty() {
                    bail!("printf needs a format, like printf \"%s\\n\", $1");
                }
                Ok(Action::Printf(args))
            }
            "next" => {
                self.bump();
                Ok(Action::Next)
            }
            other => bail!(
                "'{other}' isn't an action here (actions are print, printf and next; variables and loops aren't supported)"
            ),
        }
    }

    fn at_action_end(&self) -> bool {
        matches!(self.peek(), Tok::Semi | Tok::End | Tok::Op("}"))
    }

    /// `print a, b` or `print(a, b)`.
    fn print_args(&mut self) -> Result<Vec<Labeled>> {
        if self.at_action_end() {
            return Ok(Vec::new());
        }
        if self.is_op("(") {
            let save = self.pos;
            self.bump();
            if let Ok(list) = self.labeled_list()
                && self.is_op(")")
            {
                self.bump();
                if self.at_action_end() {
                    return Ok(list);
                }
            }
            self.pos = save;
        }
        self.labeled_list()
    }

    fn labeled_list(&mut self) -> Result<Vec<Labeled>> {
        let mut out = vec![self.labeled()?];
        while self.is_op(",") {
            self.bump();
            out.push(self.labeled()?);
        }
        Ok(out)
    }

    fn labeled(&mut self) -> Result<Labeled> {
        let start = self.toks[self.pos].start;
        let expr = self.expr()?;
        let end = self.toks[self.pos.saturating_sub(1)].end;
        let mut label = self.src[start..end.max(start)].trim().to_string();
        if let Expr::Named(name) = &expr {
            label = name.clone();
        }
        Ok(Labeled { expr, label })
    }

    fn summary(&mut self) -> Result<Summary> {
        let mut items = Vec::new();
        loop {
            let start = self.toks[self.pos].start;
            let Tok::Ident(name) = self.bump().tok else {
                return Err(self.unexpected("a summary function"));
            };
            let func = match name.as_str() {
                "count" => AggFn::Count,
                "sum" => AggFn::Sum,
                "avg" => AggFn::Avg,
                "min" => AggFn::Min,
                "max" => AggFn::Max,
                "first" => AggFn::First,
                "last" => AggFn::Last,
                "distinct" => AggFn::Distinct,
                other => bail!(
                    "'{other}' isn't a summary function (use count, sum, avg, min, max, first, last, distinct)"
                ),
            };
            self.expect_op("(")?;
            let arg = if self.is_op(")") {
                None
            } else {
                Some(self.expr()?)
            };
            self.expect_op(")")?;
            if arg.is_none() && func != AggFn::Count {
                bail!("{name}() needs a value, like {name}($3)");
            }
            let end = self.toks[self.pos - 1].end;
            items.push(AggItem {
                func,
                arg,
                label: self.src[start..end].trim().to_string(),
            });
            if self.is_op(",") {
                self.bump();
                continue;
            }
            break;
        }
        let mut by = Vec::new();
        let mut filter = None;
        loop {
            if self.is_ident("by") && by.is_empty() {
                self.bump();
                by = self.labeled_list()?;
            } else if self.is_ident("where") && filter.is_none() {
                self.bump();
                filter = Some(self.expr()?);
            } else {
                break;
            }
        }
        self.skip_semis();
        if !matches!(self.peek(), Tok::End) {
            return Err(self.unexpected("'by', 'where' or the end of the summary"));
        }
        Ok(Summary { items, by, filter })
    }

    fn expr(&mut self) -> Result<Expr> {
        let cond = self.or()?;
        if self.is_op("?") {
            self.bump();
            let a = self.expr()?;
            self.expect_op(":")?;
            let b = self.expr()?;
            return Ok(Expr::Cond(Box::new(cond), Box::new(a), Box::new(b)));
        }
        if self.is_op("=") {
            bail!("assignment isn't supported (did you mean '=='?)");
        }
        Ok(cond)
    }

    fn or(&mut self) -> Result<Expr> {
        let mut l = self.and()?;
        while self.is_op("||") {
            self.bump();
            l = Expr::Or(Box::new(l), Box::new(self.and()?));
        }
        Ok(l)
    }

    fn and(&mut self) -> Result<Expr> {
        let mut l = self.matching()?;
        while self.is_op("&&") {
            self.bump();
            l = Expr::And(Box::new(l), Box::new(self.matching()?));
        }
        Ok(l)
    }

    fn matching(&mut self) -> Result<Expr> {
        let mut l = self.comparison()?;
        while self.is_op("~") || self.is_op("!~") {
            let negate = self.is_op("!~");
            self.bump();
            let rhs = if let Tok::Regex(re) = self.peek().clone() {
                self.bump();
                MatchRhs::Static(Regex::new(&re).with_context(|| format!("invalid regex /{re}/"))?)
            } else {
                MatchRhs::Dynamic(Box::new(self.comparison()?))
            };
            l = Expr::Match(Box::new(l), rhs, negate);
        }
        Ok(l)
    }

    fn comparison(&mut self) -> Result<Expr> {
        let l = self.concat()?;
        for op in ["==", "!=", "<=", ">=", "<", ">"] {
            if self.is_op(op) {
                self.bump();
                let r = self.concat()?;
                return Ok(Expr::Bin(op_static(op), Box::new(l), Box::new(r)));
            }
        }
        Ok(l)
    }

    fn starts_operand(&self) -> bool {
        match self.peek() {
            Tok::Num(_) | Tok::Str(_) | Tok::Dollar => true,
            Tok::Op("(") => true,
            Tok::Ident(n) => !matches!(n.as_str(), "by" | "where"),
            _ => false,
        }
    }

    fn concat(&mut self) -> Result<Expr> {
        let mut l = self.additive()?;
        while self.starts_operand() {
            l = Expr::Concat(Box::new(l), Box::new(self.additive()?));
        }
        Ok(l)
    }

    fn additive(&mut self) -> Result<Expr> {
        let mut l = self.multiplicative()?;
        while self.is_op("+") || self.is_op("-") {
            let op = if self.is_op("+") { "+" } else { "-" };
            self.bump();
            l = Expr::Bin(op, Box::new(l), Box::new(self.multiplicative()?));
        }
        Ok(l)
    }

    fn multiplicative(&mut self) -> Result<Expr> {
        let mut l = self.unary()?;
        loop {
            let op = if self.is_op("*") {
                "*"
            } else if self.is_op("/") {
                "/"
            } else if self.is_op("%") {
                "%"
            } else {
                return Ok(l);
            };
            self.bump();
            l = Expr::Bin(op, Box::new(l), Box::new(self.unary()?));
        }
    }

    fn unary(&mut self) -> Result<Expr> {
        if self.is_op("!") {
            self.bump();
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        if self.is_op("-") {
            self.bump();
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        if self.is_op("+") {
            self.bump();
            return Ok(Expr::Bin(
                "+",
                Box::new(Expr::Num(0.0)),
                Box::new(self.unary()?),
            ));
        }
        let base = self.primary()?;
        if self.is_op("^") {
            self.bump();
            return Ok(Expr::Bin("^", Box::new(base), Box::new(self.unary()?)));
        }
        Ok(base)
    }

    fn primary(&mut self) -> Result<Expr> {
        let before = self.pos;
        let t = self.bump();
        match t.tok {
            Tok::Num(n) => Ok(Expr::Num(n)),
            Tok::Str(s) => Ok(Expr::Str(s)),
            Tok::Regex(re) => Ok(Expr::Match(
                Box::new(Expr::Field(Box::new(Expr::Num(0.0)))),
                MatchRhs::Static(Regex::new(&re).with_context(|| format!("invalid regex /{re}/"))?),
                false,
            )),
            Tok::Dollar => match self.peek().clone() {
                Tok::Num(n) => {
                    self.bump();
                    Ok(Expr::Field(Box::new(Expr::Num(n))))
                }
                Tok::Op("(") => {
                    self.bump();
                    let e = self.expr()?;
                    self.expect_op(")")?;
                    Ok(Expr::Field(Box::new(e)))
                }
                Tok::Ident(name) => {
                    self.bump();
                    match var(&name) {
                        Some(v) => Ok(Expr::Field(Box::new(Expr::Var(v)))),
                        None => {
                            self.uses_names = true;
                            Ok(Expr::Named(name))
                        }
                    }
                }
                Tok::Str(name) => {
                    self.bump();
                    self.uses_names = true;
                    Ok(Expr::Named(name))
                }
                _ => Err(self.unexpected("a field after '$' (like $1, $NF or $name)")),
            },
            Tok::Op("(") => {
                let e = self.expr()?;
                self.expect_op(")")?;
                Ok(e)
            }
            Tok::Ident(name) => {
                if let Some(v) = var(&name) {
                    return Ok(Expr::Var(v));
                }
                let func = match name.as_str() {
                    "length" => Func::Length,
                    "tolower" => Func::ToLower,
                    "toupper" => Func::ToUpper,
                    "substr" => Func::Substr,
                    "index" => Func::Index,
                    "int" => Func::Int,
                    "abs" => Func::Abs,
                    "trim" => Func::Trim,
                    "sprintf" => Func::Sprintf,
                    _ if AGG_NAMES.contains(&name.as_str()) => bail!(
                        "{name}() is a summary function: use it at the start of the program, like '{name}($3) by $1'"
                    ),
                    "print" | "printf" | "next" => {
                        bail!("'{name}' only works inside {{ }}, like '{{ {name} $1 }}'")
                    }
                    // Any other name is a column, named by the header row.
                    _ if !self.is_op("(") => {
                        self.uses_names = true;
                        return Ok(Expr::Named(name));
                    }
                    _ => bail!("unknown function '{name}'"),
                };
                let mut args = Vec::new();
                if self.is_op("(") {
                    self.bump();
                    if !self.is_op(")") {
                        args.push(self.expr()?);
                        while self.is_op(",") {
                            self.bump();
                            args.push(self.expr()?);
                        }
                    }
                    self.expect_op(")")?;
                } else if func != Func::Length {
                    bail!("{name} needs parentheses, like {name}($1)");
                }
                let (min, max) = match func {
                    Func::Length => (0, 1),
                    Func::Substr => (2, 3),
                    Func::Index => (2, 2),
                    Func::Sprintf => (1, usize::MAX),
                    _ => (1, 1),
                };
                if args.len() < min || args.len() > max {
                    bail!(
                        "{name}() takes {}",
                        if min == max {
                            format!("{min} argument(s)")
                        } else if max == usize::MAX {
                            format!("at least {min} argument(s)")
                        } else {
                            format!("{min} to {max} arguments")
                        }
                    );
                }
                Ok(Expr::Call(func, args))
            }
            _ => {
                self.pos = before;
                Err(self.unexpected("a value"))
            }
        }
    }
}

fn op_static(op: &str) -> &'static str {
    OPS.iter().find(|o| **o == op).copied().unwrap_or("==")
}

fn var(name: &str) -> Option<Var> {
    match name {
        "NF" => Some(Var::Nf),
        "NR" => Some(Var::Nr),
        "FNR" => Some(Var::Fnr),
        "FILENAME" => Some(Var::Filename),
        _ => None,
    }
}

// ---------------------------------------------------------------------
// Running
// ---------------------------------------------------------------------

/// How input lines split into fields.
pub enum Splitter {
    /// Runs of spaces/tabs, leading and trailing ones ignored (awk default).
    Whitespace,
    Char(char),
    Regex(Regex),
    /// CSV: quoted fields may hold the delimiter, `""`, and newlines.
    Csv(char),
}

impl Splitter {
    /// From `-F` (awk's rules: one char is literal, longer is a regex, a
    /// single space means the default) and `--csv`.
    pub fn new(sep: Option<&str>, csv: bool) -> Result<Self> {
        let sep = sep.map(|s| match s {
            "\\t" | "tab" => "\t",
            other => other,
        });
        if csv {
            let c = match sep {
                None => ',',
                Some(s) if s.chars().count() == 1 => s.chars().next().unwrap(),
                Some(s) => bail!("--csv needs a one-character separator, not '{s}'"),
            };
            return Ok(Splitter::Csv(c));
        }
        Ok(match sep {
            None | Some(" ") => Splitter::Whitespace,
            Some(s) if s.chars().count() == 1 => Splitter::Char(s.chars().next().unwrap()),
            Some(s) => Splitter::Regex(
                Regex::new(s).with_context(|| format!("invalid -F separator regex '{s}'"))?,
            ),
        })
    }
}

/// Output formats for `--to`.
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum OutFormat {
    /// Values joined by the output separator (awk's default)
    Plain,
    Csv,
    Tsv,
    Json,
    /// Aligned columns with a title row
    Table,
}

pub struct RunOpts {
    pub splitter: Splitter,
    pub header: bool,
    pub ofs: String,
    pub to: Option<OutFormat>,
    /// `--where`: only lines where this is true reach the program.
    pub filter: Option<Filter>,
}

enum Acc {
    Count(u64),
    Sum(f64),
    Avg(f64, u64),
    Min(Option<Val>),
    Max(Option<Val>),
    First(Option<Val>),
    Last(Option<Val>),
    Distinct(HashSet<String>),
}

impl Acc {
    fn new(f: AggFn) -> Self {
        match f {
            AggFn::Count => Acc::Count(0),
            AggFn::Sum => Acc::Sum(0.0),
            AggFn::Avg => Acc::Avg(0.0, 0),
            AggFn::Min => Acc::Min(None),
            AggFn::Max => Acc::Max(None),
            AggFn::First => Acc::First(None),
            AggFn::Last => Acc::Last(None),
            AggFn::Distinct => Acc::Distinct(HashSet::new()),
        }
    }

    fn add(&mut self, v: Option<Val>) {
        match self {
            Acc::Count(n) => {
                if v.as_ref().is_none_or(|v| !v.text().is_empty()) {
                    *n += 1;
                }
            }
            Acc::Sum(s) => *s += v.map_or(0.0, |v| v.num()),
            Acc::Avg(s, n) => {
                if let Some(v) = v.filter(|v| !v.text().trim().is_empty()) {
                    *s += v.num();
                    *n += 1;
                }
            }
            Acc::Min(m) => {
                if let Some(v) = v.filter(|v| !v.text().is_empty())
                    && m.as_ref().is_none_or(|cur| compare(&v, cur).is_lt())
                {
                    *m = Some(v);
                }
            }
            Acc::Max(m) => {
                if let Some(v) = v.filter(|v| !v.text().is_empty())
                    && m.as_ref().is_none_or(|cur| compare(&v, cur).is_gt())
                {
                    *m = Some(v);
                }
            }
            Acc::First(f) => {
                if f.is_none() {
                    *f = v;
                }
            }
            Acc::Last(l) => *l = v,
            Acc::Distinct(set) => {
                if let Some(v) = v {
                    set.insert(v.text());
                }
            }
        }
    }

    fn value(&self) -> Val {
        match self {
            Acc::Count(n) => Val::Num(*n as f64),
            Acc::Sum(s) => Val::Num(*s),
            Acc::Avg(s, n) => {
                if *n == 0 {
                    Val::Str(String::new())
                } else {
                    Val::Num(*s / *n as f64)
                }
            }
            Acc::Min(v) | Acc::Max(v) | Acc::First(v) | Acc::Last(v) => {
                v.clone().unwrap_or(Val::Str(String::new()))
            }
            Acc::Distinct(set) => Val::Num(set.len() as f64),
        }
    }
}

/// Runs a [`Program`] over input lines, writing results to `out`.
pub struct Runner<'a> {
    prog: &'a Program,
    opts: RunOpts,
    out: Box<dyn Write + 'a>,
    nr: usize,
    fnr: usize,
    filename: String,
    header: Option<Vec<String>>,
    header_index: HashMap<String, usize>,
    awaiting_header: bool,
    csv_pending: Option<String>,
    regex_cache: HashMap<String, Regex>,
    rows: Vec<Vec<Val>>,
    groups: Vec<(Vec<Val>, Vec<Acc>)>,
    group_index: HashMap<Vec<String>, usize>,
}

/// One input record being evaluated.
struct Record {
    line: String,
    fields: Vec<String>,
}

impl<'a> Runner<'a> {
    pub fn new(prog: &'a Program, opts: RunOpts, out: Box<dyn Write + 'a>) -> Result<Self> {
        let names = prog.uses_names || opts.filter.as_ref().is_some_and(|f| f.uses_names);
        if names && !opts.header {
            bail!("column names need a header row (the first line naming the columns)");
        }
        let format = opts.to.unwrap_or(OutFormat::Plain);
        if prog.uses_printf() && format != OutFormat::Plain {
            bail!("printf writes text as-is, so it can't be combined with --to; use print instead");
        }
        Ok(Self {
            prog,
            opts,
            out,
            nr: 0,
            fnr: 0,
            filename: String::new(),
            header: None,
            header_index: HashMap::new(),
            awaiting_header: false,
            csv_pending: None,
            regex_cache: HashMap::new(),
            rows: Vec::new(),
            groups: Vec::new(),
            group_index: HashMap::new(),
        })
    }

    fn format(&self) -> OutFormat {
        self.opts.to.unwrap_or(if self.prog.is_summary() {
            OutFormat::Table
        } else {
            OutFormat::Plain
        })
    }

    /// Starts reading a new input (resets FNR and the header).
    pub fn start_input(&mut self, name: &str) -> Result<()> {
        self.finish_csv_record()?;
        self.fnr = 0;
        self.filename = name.to_string();
        self.awaiting_header = self.opts.header;
        Ok(())
    }

    /// Feeds one line (without its newline).
    pub fn line(&mut self, line: &str) -> Result<()> {
        let fields = match &self.opts.splitter {
            Splitter::Csv(delim) => {
                let record = match self.csv_pending.take() {
                    Some(mut prev) => {
                        prev.push('\n');
                        prev.push_str(line);
                        prev
                    }
                    None => line.to_string(),
                };
                match parse_csv(&record, *delim) {
                    Some(fields) => return self.record(record, fields),
                    None => {
                        self.csv_pending = Some(record);
                        return Ok(());
                    }
                }
            }
            Splitter::Whitespace => line.split_whitespace().map(String::from).collect(),
            Splitter::Char(c) => {
                if line.is_empty() {
                    Vec::new()
                } else {
                    line.split(*c).map(String::from).collect()
                }
            }
            Splitter::Regex(re) => {
                if line.is_empty() {
                    Vec::new()
                } else {
                    re.split(line).map(String::from).collect()
                }
            }
        };
        self.record(line.to_string(), fields)
    }

    fn finish_csv_record(&mut self) -> Result<()> {
        if let Some(rest) = self.csv_pending.take() {
            // An unterminated quote at the end of input: take it as written.
            let fields = parse_csv_lenient(
                &rest,
                match self.opts.splitter {
                    Splitter::Csv(c) => c,
                    _ => ',',
                },
            );
            self.record(rest, fields)?;
        }
        Ok(())
    }

    fn record(&mut self, line: String, fields: Vec<String>) -> Result<()> {
        if self.awaiting_header {
            self.awaiting_header = false;
            self.header_index = fields
                .iter()
                .enumerate()
                .map(|(i, f)| (f.trim().to_string(), i))
                .collect();
            self.header = Some(fields.iter().map(|f| f.trim().to_string()).collect());
            return Ok(());
        }
        self.nr += 1;
        self.fnr += 1;
        let rec = Record { line, fields };
        let prog = self.prog;
        if let Some(f) = self.opts.filter.take() {
            let keep = self.eval(&f.expr, &rec);
            self.opts.filter = Some(f);
            if !keep?.truthy() {
                return Ok(());
            }
        }
        match &prog.body {
            Body::Rules(rules) => {
                for rule in rules {
                    if let Some(p) = &rule.pattern
                        && !self.eval(p, &rec)?.truthy()
                    {
                        continue;
                    }
                    let Some(actions) = &rule.actions else {
                        self.emit(vec![Val::StrNum(rec.line.clone())])?;
                        continue;
                    };
                    let mut stop = false;
                    for a in actions {
                        match a {
                            Action::Print(items) => {
                                let row = if items.is_empty() {
                                    vec![Val::StrNum(rec.line.clone())]
                                } else {
                                    let mut row = Vec::with_capacity(items.len());
                                    for l in items {
                                        if let Expr::FieldRange(a, b) = l.expr {
                                            let last = b.unwrap_or(rec.fields.len());
                                            for i in a..=last.min(rec.fields.len()) {
                                                row.push(Val::StrNum(rec.fields[i - 1].clone()));
                                            }
                                        } else {
                                            row.push(self.eval(&l.expr, &rec)?);
                                        }
                                    }
                                    row
                                };
                                self.emit(row)?;
                            }
                            Action::Printf(args) => {
                                let vals: Vec<Val> = args
                                    .iter()
                                    .map(|e| self.eval(e, &rec))
                                    .collect::<Result<_>>()?;
                                let text = sprintf(&vals[0].text(), &vals[1..]);
                                self.out.write_all(text.as_bytes())?;
                            }
                            Action::Next => {
                                stop = true;
                                break;
                            }
                        }
                    }
                    if stop {
                        break;
                    }
                }
            }
            Body::Summary(s) => {
                if let Some(f) = &s.filter
                    && !self.eval(f, &rec)?.truthy()
                {
                    return Ok(());
                }
                let key_vals: Vec<Val> =
                    s.by.iter()
                        .map(|l| self.eval(&l.expr, &rec))
                        .collect::<Result<_>>()?;
                let key: Vec<String> = key_vals.iter().map(Val::text).collect();
                let idx = match self.group_index.get(&key) {
                    Some(i) => *i,
                    None => {
                        self.groups.push((
                            key_vals,
                            s.items.iter().map(|it| Acc::new(it.func)).collect(),
                        ));
                        self.group_index.insert(key, self.groups.len() - 1);
                        self.groups.len() - 1
                    }
                };
                let vals: Vec<Option<Val>> = s
                    .items
                    .iter()
                    .map(|it| it.arg.as_ref().map(|e| self.eval(e, &rec)).transpose())
                    .collect::<Result<_>>()?;
                for (acc, v) in self.groups[idx].1.iter_mut().zip(vals) {
                    acc.add(v);
                }
            }
        }
        Ok(())
    }

    fn emit(&mut self, row: Vec<Val>) -> Result<()> {
        match self.format() {
            OutFormat::Plain => {
                let line: Vec<String> = row.iter().map(Val::text).collect();
                writeln!(self.out, "{}", line.join(&self.opts.ofs))?;
            }
            OutFormat::Csv | OutFormat::Tsv => {
                if self.rows.is_empty() && self.opts.header {
                    // Title row once, before the first data row.
                    if let Some(labels) = self.labels() {
                        let titles: Vec<Val> = labels.into_iter().map(Val::Str).collect();
                        let line = delimited_row(&titles, self.format());
                        writeln!(self.out, "{line}")?;
                    }
                    self.rows.push(Vec::new());
                }
                let line = delimited_row(&row, self.format());
                writeln!(self.out, "{line}")?;
            }
            OutFormat::Json | OutFormat::Table => self.rows.push(row),
        }
        Ok(())
    }

    /// Column titles: what each print item / summary column was written as,
    /// with `$3` shown as the header's name for column 3 when known.
    fn labels(&self) -> Option<Vec<String>> {
        let raw = match &self.prog.body {
            Body::Rules(_) => self.prog.print_labels()?,
            Body::Summary(s) => {
                s.by.iter()
                    .map(|l| l.label.clone())
                    .chain(s.items.iter().map(|i| i.label.clone()))
                    .collect()
            }
        };
        let mut expanded = Vec::new();
        for l in raw {
            let range = l
                .strip_prefix('$')
                .and_then(|r| r.split_once('-'))
                .and_then(|(a, b)| Some((a.parse::<usize>().ok()?, b.parse::<usize>().ok())));
            match (range, &self.header) {
                (Some((a, b)), Some(h)) => {
                    let last = b.unwrap_or(h.len()).min(h.len());
                    expanded.extend(h.iter().take(last).skip(a.saturating_sub(1)).cloned());
                }
                (Some(_), None) => return None,
                (None, _) => expanded.push(l),
            }
        }
        Some(
            expanded
                .into_iter()
                .map(|l| match (&self.header, l.strip_prefix('$')) {
                    (Some(h), Some(n)) => n
                        .parse::<usize>()
                        .ok()
                        .and_then(|i| i.checked_sub(1))
                        .and_then(|i| h.get(i).cloned())
                        .unwrap_or(l),
                    _ => l,
                })
                .collect(),
        )
    }

    /// Writes summaries and buffered table/JSON rows.
    pub fn finish(mut self) -> Result<()> {
        self.finish_csv_record()?;
        let format = self.format();
        if let Body::Summary(_) = &self.prog.body {
            let groups = std::mem::take(&mut self.groups);
            for (key, accs) in groups {
                let mut row = key;
                row.extend(accs.iter().map(Acc::value));
                match format {
                    OutFormat::Json | OutFormat::Table => self.rows.push(row),
                    _ => self.emit(row)?,
                }
            }
        }
        match format {
            OutFormat::Table => {
                let labels = self.labels();
                let rows = std::mem::take(&mut self.rows);
                write_table(&mut self.out, labels.as_deref(), &rows)?;
            }
            OutFormat::Json => {
                let labels = self
                    .labels()
                    .filter(|_| self.opts.header || self.prog.is_summary());
                let rows: Vec<serde_json::Value> = self
                    .rows
                    .iter()
                    .map(|row| match &labels {
                        Some(names) if names.len() == row.len() => serde_json::Value::Object(
                            names
                                .iter()
                                .cloned()
                                .zip(row.iter().map(Val::to_json))
                                .collect(),
                        ),
                        _ => serde_json::Value::Array(row.iter().map(Val::to_json).collect()),
                    })
                    .collect();
                writeln!(self.out, "{}", serde_json::to_string_pretty(&rows)?)?;
            }
            _ => {}
        }
        self.out.flush()?;
        Ok(())
    }

    fn field(&self, rec: &Record, i: f64) -> Result<Val> {
        if i < 0.0 {
            bail!(
                "${} doesn't exist (fields start at $1; $0 is the whole line)",
                format_num(i)
            );
        }
        let i = i as usize;
        Ok(Val::StrNum(if i == 0 {
            rec.line.clone()
        } else {
            rec.fields.get(i - 1).cloned().unwrap_or_default()
        }))
    }

    fn regex(&mut self, pat: &str) -> Result<Regex> {
        if let Some(re) = self.regex_cache.get(pat) {
            return Ok(re.clone());
        }
        let re = Regex::new(pat).with_context(|| format!("invalid regex '{pat}'"))?;
        if self.regex_cache.len() < 256 {
            self.regex_cache.insert(pat.to_string(), re.clone());
        }
        Ok(re)
    }

    fn eval(&mut self, e: &Expr, rec: &Record) -> Result<Val> {
        Ok(match e {
            Expr::Num(n) => Val::Num(*n),
            Expr::Str(s) => Val::Str(s.clone()),
            Expr::Field(i) => {
                let i = self.eval(i, rec)?.num();
                self.field(rec, i)?
            }
            Expr::Named(name) => {
                let i = *self.header_index.get(name).ok_or_else(|| {
                    let cols = self
                        .header
                        .as_ref()
                        .map(|h| h.join(", "))
                        .unwrap_or_default();
                    anyhow!(
                        "there's no column named '{name}'; the first line names the columns: {cols}"
                    )
                })?;
                Val::StrNum(rec.fields.get(i).cloned().unwrap_or_default())
            }
            Expr::Var(v) => match v {
                Var::Nf => Val::Num(rec.fields.len() as f64),
                Var::Nr => Val::Num(self.nr as f64),
                Var::Fnr => Val::Num(self.fnr as f64),
                Var::Filename => Val::Str(self.filename.clone()),
            },
            Expr::Not(x) => Val::Num(if self.eval(x, rec)?.truthy() {
                0.0
            } else {
                1.0
            }),
            Expr::Neg(x) => Val::Num(-self.eval(x, rec)?.num()),
            Expr::And(a, b) => {
                Val::Num((self.eval(a, rec)?.truthy() && self.eval(b, rec)?.truthy()) as u8 as f64)
            }
            Expr::Or(a, b) => {
                Val::Num((self.eval(a, rec)?.truthy() || self.eval(b, rec)?.truthy()) as u8 as f64)
            }
            Expr::Cond(c, a, b) => {
                if self.eval(c, rec)?.truthy() {
                    self.eval(a, rec)?
                } else {
                    self.eval(b, rec)?
                }
            }
            Expr::Match(l, rhs, negate) => {
                let text = self.eval(l, rec)?.text();
                let hit = match rhs {
                    MatchRhs::Static(re) => re.is_match(&text),
                    MatchRhs::Dynamic(p) => {
                        let pat = self.eval(p, rec)?.text();
                        self.regex(&pat)?.is_match(&text)
                    }
                };
                Val::Num((hit != *negate) as u8 as f64)
            }
            Expr::Concat(a, b) => {
                let mut s = self.eval(a, rec)?.text();
                s.push_str(&self.eval(b, rec)?.text());
                Val::Str(s)
            }
            Expr::Bin(op, a, b) => {
                let x = self.eval(a, rec)?;
                let y = self.eval(b, rec)?;
                match *op {
                    "==" => Val::Num(compare(&x, &y).is_eq() as u8 as f64),
                    "!=" => Val::Num(compare(&x, &y).is_ne() as u8 as f64),
                    "<" => Val::Num(compare(&x, &y).is_lt() as u8 as f64),
                    "<=" => Val::Num(compare(&x, &y).is_le() as u8 as f64),
                    ">" => Val::Num(compare(&x, &y).is_gt() as u8 as f64),
                    ">=" => Val::Num(compare(&x, &y).is_ge() as u8 as f64),
                    "+" => Val::Num(x.num() + y.num()),
                    "-" => Val::Num(x.num() - y.num()),
                    "*" => Val::Num(x.num() * y.num()),
                    "^" => Val::Num(x.num().powf(y.num())),
                    "/" | "%" => {
                        let d = y.num();
                        if d == 0.0 {
                            bail!("division by zero (line {} of {})", self.fnr, self.filename);
                        }
                        Val::Num(if *op == "/" { x.num() / d } else { x.num() % d })
                    }
                    other => bail!("unsupported operator {other}"),
                }
            }
            Expr::FieldRange(a, b) => {
                let last = b.unwrap_or(rec.fields.len()).min(rec.fields.len());
                let ofs = self.opts.ofs.clone();
                Val::StrNum(
                    rec.fields
                        .get(a.saturating_sub(1)..last.max(a.saturating_sub(1)))
                        .unwrap_or(&[])
                        .join(&ofs),
                )
            }
            Expr::Call(f, args) => {
                let vals: Vec<Val> = args
                    .iter()
                    .map(|a| self.eval(a, rec))
                    .collect::<Result<_>>()?;
                let s = |i: usize| vals.get(i).map(Val::text).unwrap_or_default();
                match f {
                    Func::Length => Val::Num(
                        (if vals.is_empty() {
                            rec.line.clone()
                        } else {
                            s(0)
                        })
                        .chars()
                        .count() as f64,
                    ),
                    Func::ToLower => Val::Str(s(0).to_lowercase()),
                    Func::ToUpper => Val::Str(s(0).to_uppercase()),
                    Func::Trim => Val::Str(s(0).trim().to_string()),
                    Func::Int => Val::Num(vals[0].num().trunc()),
                    Func::Abs => Val::Num(vals[0].num().abs()),
                    Func::Index => Val::Num(
                        s(0).find(&s(1))
                            .map(|b| s(0)[..b].chars().count() + 1)
                            .unwrap_or(0) as f64,
                    ),
                    Func::Substr => {
                        let chars: Vec<char> = s(0).chars().collect();
                        let start = vals[1].num().round() as i64;
                        let len = vals.get(2).map_or(i64::MAX, |v| v.num().round() as i64);
                        let from = start.max(1);
                        let to = if len == i64::MAX {
                            i64::MAX
                        } else {
                            start.saturating_add(len)
                        };
                        let from_i = from.saturating_sub(1).clamp(0, chars.len() as i64) as usize;
                        let to_i = to.saturating_sub(1).clamp(0, chars.len() as i64) as usize;
                        Val::Str(if to_i > from_i {
                            chars[from_i..to_i].iter().collect()
                        } else {
                            String::new()
                        })
                    }
                    Func::Sprintf => Val::Str(sprintf(&s(0), &vals[1..])),
                }
            }
        })
    }
}

fn delimited_row(row: &[Val], format: OutFormat) -> String {
    let delim = if format == OutFormat::Tsv { '\t' } else { ',' };
    row.iter()
        .map(|v| {
            let t = v.text();
            if format == OutFormat::Tsv {
                t.replace(['\t', '\n'], " ")
            } else if t.contains([',', '"', '\n', '\r']) || t.starts_with(' ') || t.ends_with(' ') {
                format!("\"{}\"", t.replace('"', "\"\""))
            } else {
                t
            }
        })
        .collect::<Vec<_>>()
        .join(&delim.to_string())
}

fn write_table(out: &mut dyn Write, labels: Option<&[String]>, rows: &[Vec<Val>]) -> Result<()> {
    let cols = rows
        .iter()
        .map(Vec::len)
        .chain(labels.map(<[String]>::len))
        .max()
        .unwrap_or(0);
    if cols == 0 {
        return Ok(());
    }
    let cells: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            (0..cols)
                .map(|i| r.get(i).map(Val::text).unwrap_or_default())
                .collect()
        })
        .collect();
    let numeric: Vec<bool> = (0..cols)
        .map(|i| {
            rows.iter()
                .any(|r| r.get(i).is_some_and(|v| v.numeric().is_some()))
                && rows.iter().all(|r| {
                    r.get(i)
                        .is_none_or(|v| v.numeric().is_some() || v.text().is_empty())
                })
        })
        .collect();
    let mut widths = vec![0usize; cols];
    for (i, w) in widths.iter_mut().enumerate() {
        *w = cells
            .iter()
            .map(|r| r[i].chars().count())
            .max()
            .unwrap_or(0);
        if let Some(l) = labels.and_then(|l| l.get(i)) {
            *w = (*w).max(l.chars().count());
        }
    }
    let line = |vals: &[String], align: bool| -> String {
        let parts: Vec<String> = vals
            .iter()
            .enumerate()
            .map(|(i, v)| {
                let pad = widths[i].saturating_sub(v.chars().count());
                if align && numeric[i] {
                    format!("{}{v}", " ".repeat(pad))
                } else if i + 1 == cols {
                    v.clone()
                } else {
                    format!("{v}{}", " ".repeat(pad))
                }
            })
            .collect();
        parts.join("  ").trim_end().to_string()
    };
    if let Some(l) = labels {
        let padded: Vec<String> = (0..cols)
            .map(|i| l.get(i).cloned().unwrap_or_default())
            .collect();
        writeln!(out, "{}", line(&padded, false))?;
        let rule: Vec<String> = widths.iter().map(|w| "-".repeat(*w)).collect();
        writeln!(out, "{}", rule.join("  "))?;
    }
    for r in &cells {
        writeln!(out, "{}", line(r, true))?;
    }
    Ok(())
}

/// Parses one CSV record; `None` when it ends inside quotes (the record
/// continues on the next line).
fn parse_csv(record: &str, delim: char) -> Option<Vec<String>> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    let mut chars = record.chars().peekable();
    let mut at_field_start = true;
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    cur.push('"');
                    chars.next();
                } else {
                    in_quotes = false;
                }
            } else {
                cur.push(c);
            }
            continue;
        }
        if c == '"' && at_field_start {
            in_quotes = true;
            at_field_start = false;
        } else if c == delim {
            fields.push(std::mem::take(&mut cur));
            at_field_start = true;
        } else {
            cur.push(c);
            at_field_start = false;
        }
    }
    if in_quotes {
        return None;
    }
    if !record.is_empty() || !fields.is_empty() {
        fields.push(cur);
    }
    Some(fields)
}

fn parse_csv_lenient(record: &str, delim: char) -> Vec<String> {
    parse_csv(&format!("{record}\""), delim).unwrap_or_else(|| vec![record.to_string()])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_with(src: &str, input: &str, opts: RunOpts) -> String {
        let prog = Program::parse(src).unwrap();
        let mut buf = Vec::new();
        {
            let mut r = Runner::new(&prog, opts, Box::new(&mut buf)).unwrap();
            r.start_input("t").unwrap();
            for line in input.lines() {
                r.line(line).unwrap();
            }
            r.finish().unwrap();
        }
        String::from_utf8(buf).unwrap()
    }

    fn plain(sep: Option<&str>) -> RunOpts {
        RunOpts {
            splitter: Splitter::new(sep, false).unwrap(),
            header: false,
            ofs: " ".into(),
            to: None,
            filter: None,
        }
    }

    fn run(src: &str, input: &str) -> String {
        run_with(src, input, plain(None))
    }

    #[test]
    fn prints_fields_patterns_and_actions() {
        let t = "alice 30 paris\nbob 25 rome\ncarol 41 oslo\n";
        assert_eq!(run("{print $1}", t), "alice\nbob\ncarol\n");
        assert_eq!(run("$2 > 28", t), "alice 30 paris\ncarol 41 oslo\n");
        assert_eq!(run("/rome/ {print $3, NR}", t), "rome 2\n");
        assert_eq!(run("{print $NF}", t), "paris\nrome\noslo\n");
        assert_eq!(run("{print $(NF-1)}", t), "30\n25\n41\n");
        assert_eq!(
            run("{print $1 \"-\" $3}", t),
            "alice-paris\nbob-rome\ncarol-oslo\n"
        );
        assert_eq!(
            run("NR == 2 {print toupper($1); next} NR == 2 {print \"x\"}", t),
            "BOB\n"
        );
        assert_eq!(run("$1 ~ /^c/ {print length($1)}", t), "5\n");
        assert_eq!(
            run("{print substr($1, 2, 3), index($1, \"l\")}", "alice\n"),
            "lic 2\n"
        );
        assert_eq!(
            run("{print ($2 > 26 ? \"old\" : \"young\")}", t),
            "old\nyoung\nold\n"
        );
    }

    #[test]
    fn huge_numbers_dont_panic_or_allocate() {
        assert_eq!(
            run(
                "{print substr($1, -1e300, -1e300) \"|\" substr($1, 1e300)}",
                "abc\n"
            ),
            "|\n"
        );
        assert_eq!(
            sprintf("%99999999999999999999d", &[Val::Num(1.0)]).len(),
            MAX_PAD
        );
        assert_eq!(
            sprintf("%.99999999999f", &[Val::Num(1.0)]).len(),
            MAX_PAD + 2
        );
        assert_eq!(run("{print $99999999999999999999}", "a\n"), "\n");
    }

    #[test]
    fn numbers_compare_and_format_like_awk() {
        assert_eq!(run("$1 < $2", "10 9\n9 10\n"), "9 10\n");
        assert_eq!(run("$1 < $2", "b a\na b\n"), "a b\n");
        assert_eq!(run("{print $1 / 3}", "10\n"), "3.33333\n");
        assert_eq!(run("{print $1 * 2}", "2.5\n"), "5\n");
        assert_eq!(run("{print $1 + 0}", "12abc\n"), "12\n");
        assert_eq!(run("{print 1e20}", "x\n"), "1e+20\n");
    }

    #[test]
    fn printf_formats() {
        assert_eq!(
            sprintf(
                "%5.2f|%-4s|%03d|%x|%%",
                &[
                    Val::Num(4.56789),
                    Val::Str("ab".into()),
                    Val::Num(7.0),
                    Val::Num(255.0)
                ]
            ),
            " 4.57|ab  |007|ff|%"
        );
        assert_eq!(sprintf("%e", &[Val::Num(1500.0)]), "1.500000e+03");
        assert_eq!(
            sprintf("%g %g", &[Val::Num(0.0001), Val::Num(123456789.0)]),
            "0.0001 1.23457e+08"
        );
        assert_eq!(
            sprintf("%+d %5s", &[Val::Num(4.0), Val::Str("x".into())]),
            "+4     x"
        );
        assert_eq!(run("{printf \"%s=%d\\n\", $1, $2}", "a 1\n"), "a=1\n");
    }

    #[test]
    fn separators_and_csv() {
        assert_eq!(run_with("{print $2}", "a:b:c\n", plain(Some(":"))), "b\n");
        assert_eq!(
            run_with("{print $2}", "a1b22c\n", plain(Some("[0-9]+"))),
            "b\n"
        );
        let csv = RunOpts {
            splitter: Splitter::new(None, true).unwrap(),
            header: false,
            ofs: "|".into(),
            to: None,
            filter: None,
        };
        assert_eq!(
            run_with("{print $2, $3}", "1,\"Smith, J\",\"say \"\"hi\"\"\"\n", csv),
            "Smith, J|say \"hi\"\n"
        );
        let csv = RunOpts {
            splitter: Splitter::new(None, true).unwrap(),
            header: false,
            ofs: "|".into(),
            to: None,
            filter: None,
        };
        assert_eq!(
            run_with("{print NR, $2}", "1,\"two\nlines\"\n2,x\n", csv),
            "1|two\nlines\n2|x\n"
        );
    }

    #[test]
    fn header_names_and_summaries() {
        let t = "name,region,amount\na,east,10\nb,west,5\nc,east,2.5\n";
        let opts = |to| RunOpts {
            splitter: Splitter::new(Some(","), true).unwrap(),
            header: true,
            ofs: " ".into(),
            to,
            filter: None,
        };
        assert_eq!(
            run_with("$amount > 4 {print $name}", t, opts(None)),
            "a\nb\n"
        );
        assert_eq!(
            run_with("sum($amount), count() by $region", t, opts(None)),
            "region  sum($amount)  count()\n------  ------------  -------\neast            12.5        2\nwest               5        1\n"
        );
        assert_eq!(
            run_with("sum($3) by $2 where $3 > 3", t, opts(Some(OutFormat::Csv))),
            "region,sum($3)\neast,10\nwest,5\n"
        );
        assert_eq!(
            run_with(
                "avg($amount), max($name), distinct($region)",
                t,
                opts(Some(OutFormat::Json))
            ),
            "[\n  {\n    \"avg($amount)\": 5.833333333333333,\n    \"max($name)\": \"c\",\n    \"distinct($region)\": 2\n  }\n]\n"
        );
        assert_eq!(
            run_with("{print $name, $amount}", t, opts(Some(OutFormat::Table))),
            "name  amount\n----  ------\na         10\nb          5\nc        2.5\n"
        );
    }

    #[test]
    fn bare_names_shorthand_and_filter() {
        let t = "name,region,amount\na,east,10\nb,west,5\n";
        let opts = |filter: Option<&str>| RunOpts {
            splitter: Splitter::new(Some(","), true).unwrap(),
            header: true,
            ofs: " ".into(),
            to: None,
            filter: filter.map(|f| Filter::parse(f).unwrap()),
        };
        assert_eq!(
            run_with("sum(amount) by region", t, opts(None))
                .lines()
                .nth(2)
                .unwrap(),
            "east             10"
        );
        assert_eq!(run_with("amount > 6 {print name}", t, opts(None)), "a\n");
        let prog = Program::columns(Program::columns_shorthand("region, 1").unwrap());
        let mut buf = Vec::new();
        {
            let mut r = Runner::new(&prog, opts(Some("amount < 6")), Box::new(&mut buf)).unwrap();
            r.start_input("t").unwrap();
            for line in t.lines() {
                r.line(line).unwrap();
            }
            r.finish().unwrap();
        }
        assert_eq!(String::from_utf8(buf).unwrap(), "west b\n");
        assert!(Program::columns_shorthand("$3 > 1").is_none());
        assert!(Program::columns_shorthand("{print}").is_none());
        assert!(matches!(
            Program::columns_shorthand("2-").unwrap()[0],
            Column::Range(2, None)
        ));
        let prog = Program::columns(Program::columns_shorthand("2-").unwrap());
        let mut buf = Vec::new();
        {
            let mut r = Runner::new(&prog, plain(None), Box::new(&mut buf)).unwrap();
            r.start_input("t").unwrap();
            r.line("a b c d").unwrap();
            r.finish().unwrap();
        }
        assert_eq!(String::from_utf8(buf).unwrap(), "b c d\n");
    }

    #[test]
    fn helpful_errors() {
        for (bad, hint) in [
            ("", "empty"),
            ("BEGIN {print}", "BEGIN/END"),
            ("{x = 1}", "isn't an action"),
            ("$1 = 2", "assignment"),
            ("{print foo(1)}", "unknown function"),
            ("{print sum($1)}", "summary function"),
            ("{print \"a}", "unterminated"),
            ("{print $1", "'}'"),
        ] {
            let err = Program::parse(bad).unwrap_err().to_string();
            assert!(err.contains(hint), "{bad}: {err}");
        }
        let prog = Program::parse("{print $price}").unwrap();
        assert!(Runner::new(&prog, plain(None), Box::new(std::io::sink())).is_err());
    }
}
