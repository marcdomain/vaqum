//! The sed-style scripts `vaqum replace` runs.
//!
//! A script is one or more commands, separated by `;` or newlines (or
//! given as several `-e`). Each command is `[address[,address]][!]cmd`:
//!
//! * addresses: `N` (line number), `$` (last line), `/regex/`, and ranges
//!   `A,B` where B may also be `+N` (N more lines)
//! * `s/regex/replacement/[g][i][p][N]`: any delimiter works (`s|a|b|`);
//!   `&` or `$0` is the whole match, `\1`/`$1`/`${name}` are groups
//! * `d` delete, `p` print, `q` quit, `y/abc/xyz/` transliterate
//! * `i text`, `a text`, `c text`: insert before, append after, or change
//!   the line (the text runs to the end of the command's line)
//!
//! Regexes use extended syntax (like `sed -E`): `(a|b)+`, `\d`, `\w`.

use anyhow::{Context, Result, bail};
use regex::{Regex, RegexBuilder};

#[derive(Debug)]
enum Addr {
    Line(usize),
    Last,
    Regex(Regex),
}

#[derive(Debug)]
enum End {
    Addr(Addr),
    Plus(usize),
}

#[derive(Debug)]
enum Op {
    Subst {
        re: Regex,
        repl: String,
        global: bool,
        nth: usize,
        print: bool,
    },
    Delete,
    Print,
    Quit,
    Insert(String),
    Append(String),
    Change(String),
    Translit(Vec<(char, char)>),
}

/// One command; build them from the plain `replace` flags with the
/// constructors below, or parse a script with [`Script::parse`].
#[derive(Debug)]
pub struct Cmd {
    start: Option<Addr>,
    end: Option<End>,
    negate: bool,
    op: Op,
}

/// Which lines a command applies to.
pub enum Scope {
    All,
    /// 1-based, inclusive; `None` = through the last line.
    Lines(usize, Option<usize>),
    /// Lines the regex matches (`negate`: lines it doesn't).
    Matching(Regex, bool),
}

impl Cmd {
    fn scoped(scope: Scope, op: Op) -> Self {
        let (start, end, negate) = match scope {
            Scope::All => (None, None, false),
            Scope::Lines(a, Some(b)) if b == a => (Some(Addr::Line(a)), None, false),
            Scope::Lines(a, Some(b)) => {
                (Some(Addr::Line(a)), Some(End::Addr(Addr::Line(b))), false)
            }
            Scope::Lines(a, None) => (Some(Addr::Line(a)), Some(End::Addr(Addr::Last)), false),
            Scope::Matching(re, negate) => (Some(Addr::Regex(re)), None, negate),
        };
        Cmd {
            start,
            end,
            negate,
            op,
        }
    }

    /// Replace matches of `re` with `template` (regex-crate syntax: `$1`,
    /// `${name}`, `$$` for a literal dollar), every match or just the first.
    pub fn replace(re: Regex, template: String, every: bool, scope: Scope) -> Self {
        Self::scoped(
            scope,
            Op::Subst {
                re,
                repl: template,
                global: every,
                nth: 1,
                print: false,
            },
        )
    }

    pub fn delete(scope: Scope) -> Self {
        Self::scoped(scope, Op::Delete)
    }

    pub fn insert_before(scope: Scope, text: String) -> Self {
        Self::scoped(scope, Op::Insert(text))
    }

    pub fn insert_after(scope: Scope, text: String) -> Self {
        Self::scoped(scope, Op::Append(text))
    }
}

/// A parsed script, ready to run over any number of texts.
#[derive(Debug)]
pub struct Script {
    cmds: Vec<Cmd>,
}

/// What running a script over one text produced.
pub struct Outcome {
    pub text: String,
    /// Lines the script touched (substituted, deleted, inserted, …).
    pub changed_lines: usize,
}

impl Script {
    pub fn new(cmds: Vec<Cmd>) -> Self {
        Self { cmds }
    }

    /// Parses every `--script` expression.
    pub fn parse(exprs: &[String]) -> Result<Self> {
        let mut cmds = Vec::new();
        for e in exprs {
            let mut p = Parser {
                chars: e.chars().collect(),
                pos: 0,
            };
            p.commands(&mut cmds)
                .with_context(|| format!("in script '{e}'"))?;
        }
        if cmds.is_empty() {
            bail!("the script is empty");
        }
        Ok(Self { cmds })
    }

    /// Whether the script can only print (so it never changes files).
    pub fn is_print_only(&self) -> bool {
        self.cmds.iter().all(|c| matches!(c.op, Op::Print))
    }

    /// Runs the script over `text`. With `quiet` (like `sed -n`), lines are
    /// only output by `p` / the `p` flag.
    pub fn run(&self, text: &str, quiet: bool) -> Outcome {
        let lines: Vec<(&str, &str)> = split_lines(text);
        let eol_default = if text.contains("\r\n") { "\r\n" } else { "\n" };
        let total = lines.len();
        let mut active = vec![false; self.cmds.len()];
        let mut range_end_line: Vec<Option<usize>> = vec![None; self.cmds.len()];
        let mut out = String::with_capacity(text.len());
        let mut changed = 0usize;

        'lines: for (idx, (body, eol)) in lines.iter().enumerate() {
            let n = idx + 1;
            let is_last = n == total;
            // A line's own terminator, or the file's usual one for text we
            // add after a final line that had none.
            let add_eol = if eol.is_empty() { eol_default } else { eol };
            let mut space = body.to_string();
            let mut appended: Vec<String> = Vec::new();
            let mut touched = false;

            for (ci, cmd) in self.cmds.iter().enumerate() {
                let (selected, range_closes) = select(
                    cmd,
                    n,
                    &space,
                    is_last,
                    &mut active[ci],
                    &mut range_end_line[ci],
                );
                if selected == cmd.negate {
                    continue;
                }
                match &cmd.op {
                    Op::Subst {
                        re,
                        repl,
                        global,
                        nth,
                        print,
                    } => {
                        if let Some(new) = substitute(re, repl, &space, *global, *nth) {
                            if new != space {
                                touched = true;
                            }
                            space = new;
                            if *print {
                                out.push_str(&space);
                                out.push_str(add_eol);
                            }
                        }
                    }
                    Op::Delete => {
                        changed += 1;
                        flush_appended(&mut out, &appended, add_eol);
                        continue 'lines;
                    }
                    Op::Print => {
                        out.push_str(&space);
                        out.push_str(add_eol);
                    }
                    Op::Quit => {
                        if !quiet {
                            out.push_str(&space);
                            out.push_str(eol);
                        }
                        flush_appended(&mut out, &appended, add_eol);
                        if touched {
                            changed += 1;
                        }
                        // Like sed, nothing after this line is output.
                        changed += total - n;
                        return Outcome {
                            text: out,
                            changed_lines: changed,
                        };
                    }
                    Op::Insert(t) => {
                        out.push_str(t);
                        out.push_str(add_eol);
                        changed += 1;
                    }
                    Op::Append(t) => {
                        appended.push(t.clone());
                        changed += 1;
                    }
                    Op::Change(t) => {
                        // For a range, the text replaces the whole range once,
                        // at its end.
                        if cmd.end.is_none() || cmd.negate || range_closes {
                            out.push_str(t);
                            out.push_str(add_eol);
                        }
                        changed += 1;
                        flush_appended(&mut out, &appended, add_eol);
                        continue 'lines;
                    }
                    Op::Translit(map) => {
                        let new: String = space
                            .chars()
                            .map(|c| map.iter().find(|(a, _)| *a == c).map_or(c, |(_, b)| *b))
                            .collect();
                        if new != space {
                            touched = true;
                        }
                        space = new;
                    }
                }
            }
            if touched {
                changed += 1;
            }
            if !quiet {
                out.push_str(&space);
                out.push_str(eol);
            }
            flush_appended(&mut out, &appended, add_eol);
        }
        Outcome {
            text: out,
            changed_lines: changed,
        }
    }
}

fn flush_appended(out: &mut String, appended: &[String], eol: &str) {
    if appended.is_empty() {
        return;
    }
    // A final line without a newline gets one before appended text.
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(eol);
    }
    for t in appended {
        out.push_str(t);
        out.push_str(eol);
    }
}

/// Splits text into (line, terminator) pairs, keeping `\r\n` vs `\n` and
/// whether the last line had one.
fn split_lines(text: &str) -> Vec<(&str, &str)> {
    let mut out = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        match rest.find('\n') {
            Some(i) => {
                let (line, eol) = if i > 0 && rest.as_bytes()[i - 1] == b'\r' {
                    (&rest[..i - 1], &rest[i - 1..=i])
                } else {
                    (&rest[..i], &rest[i..=i])
                };
                out.push((line, eol));
                rest = &rest[i + 1..];
            }
            None => {
                out.push((rest, ""));
                rest = "";
            }
        }
    }
    out
}

/// Whether `cmd`'s address selects line `n`, updating its range state.
/// The second value says a range ends on this line.
fn select(
    cmd: &Cmd,
    n: usize,
    space: &str,
    is_last: bool,
    active: &mut bool,
    end_line: &mut Option<usize>,
) -> (bool, bool) {
    let Some(start) = &cmd.start else {
        return (true, false);
    };
    let hit = |a: &Addr| match a {
        Addr::Line(l) => *l == n,
        Addr::Last => is_last,
        Addr::Regex(re) => re.is_match(space),
    };
    let Some(end) = &cmd.end else {
        return (hit(start), false);
    };
    if *active {
        let closes = match end {
            End::Plus(_) => end_line.is_some_and(|e| n >= e),
            End::Addr(Addr::Line(l)) => n >= *l,
            End::Addr(a) => hit(a),
        };
        if closes {
            *active = false;
        }
        return (true, closes || is_last);
    }
    if !hit(start) {
        return (false, false);
    }
    // The range starts here; it may end on this same line.
    let closes_now = match end {
        End::Plus(k) => {
            *end_line = Some(n.saturating_add(*k));
            *k == 0
        }
        End::Addr(Addr::Line(l)) => *l <= n,
        End::Addr(Addr::Last) => is_last,
        End::Addr(Addr::Regex(_)) => false,
    };
    *active = !closes_now;
    (true, closes_now || is_last)
}

/// One `s` command on one line; `None` when nothing matched.
fn substitute(re: &Regex, repl: &str, line: &str, global: bool, nth: usize) -> Option<String> {
    let mut out = String::with_capacity(line.len());
    let mut last = 0;
    let mut count = 0;
    let mut any = false;
    for caps in re.captures_iter(line) {
        count += 1;
        let m = caps.get(0).expect("group 0 always matches");
        if count < nth {
            continue;
        }
        out.push_str(&line[last..m.start()]);
        caps.expand(repl, &mut out);
        last = m.end();
        any = true;
        if !global {
            break;
        }
    }
    if !any {
        return None;
    }
    out.push_str(&line[last..]);
    Some(out)
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.chars.get(self.pos).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek();
        self.pos += 1;
        c
    }

    fn skip_space(&mut self, newlines: bool) {
        while let Some(c) = self.peek() {
            if c == ' ' || c == '\t' || (newlines && (c == '\n' || c == ';')) {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn commands(&mut self, out: &mut Vec<Cmd>) -> Result<()> {
        loop {
            self.skip_space(true);
            if self.peek().is_none() {
                return Ok(());
            }
            out.push(self.command()?);
            self.skip_space(false);
            match self.peek() {
                None => return Ok(()),
                Some(';') | Some('\n') => {
                    self.pos += 1;
                }
                Some('}') => bail!("'{{ }}' blocks aren't supported; use separate commands"),
                Some(c) => bail!("unexpected '{c}' after a command (separate commands with ';')"),
            }
        }
    }

    fn command(&mut self) -> Result<Cmd> {
        let start = self.address()?;
        let mut end = None;
        if start.is_some() && self.peek() == Some(',') {
            self.pos += 1;
            self.skip_space(false);
            if self.peek() == Some('+') {
                self.pos += 1;
                end = Some(End::Plus(
                    self.number()?.context("expected a number after '+'")?,
                ));
            } else {
                end = Some(End::Addr(
                    self.address()?
                        .context("expected a second address after ','")?,
                ));
            }
        }
        self.skip_space(false);
        let mut negate = false;
        if self.peek() == Some('!') {
            negate = true;
            self.pos += 1;
            self.skip_space(false);
        }
        if start.is_none() && negate {
            bail!("'!' needs an address before it");
        }
        let op = match self.bump() {
            Some('s') => self.subst()?,
            Some('d') => Op::Delete,
            Some('p') => Op::Print,
            Some('q') => Op::Quit,
            Some('y') => self.translit()?,
            Some('i') => Op::Insert(self.text_arg()?),
            Some('a') => Op::Append(self.text_arg()?),
            Some('c') => Op::Change(self.text_arg()?),
            Some(c) => {
                bail!("unknown command '{c}' (vaqum replace supports s, d, p, q, y, i, a, c)")
            }
            None => bail!("expected a command after the address"),
        };
        Ok(Cmd {
            start,
            end,
            negate,
            op,
        })
    }

    /// `Ok(None)` when there are no digits here.
    fn number(&mut self) -> Result<Option<usize>> {
        let begin = self.pos;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.pos += 1;
        }
        if self.pos == begin {
            return Ok(None);
        }
        let digits: String = self.chars[begin..self.pos].iter().collect();
        digits
            .parse()
            .map(Some)
            .map_err(|_| anyhow::anyhow!("the number {digits} is too large"))
    }

    fn address(&mut self) -> Result<Option<Addr>> {
        match self.peek() {
            Some(c) if c.is_ascii_digit() => {
                let n = self.number()?.context("expected a line number")?;
                if n == 0 {
                    bail!("line numbers start at 1");
                }
                Ok(Some(Addr::Line(n)))
            }
            Some('$') => {
                self.pos += 1;
                Ok(Some(Addr::Last))
            }
            Some('/') => {
                self.pos += 1;
                let pat = self.delimited('/')?;
                let mut ci = false;
                if self.peek() == Some('I') {
                    ci = true;
                    self.pos += 1;
                }
                Ok(Some(Addr::Regex(build_regex(&pat, ci)?)))
            }
            _ => Ok(None),
        }
    }

    /// Reads up to an unescaped `delim`, turning `\delim` into `delim` and
    /// keeping every other escape for the regex / replacement.
    fn delimited(&mut self, delim: char) -> Result<String> {
        let mut s = String::new();
        loop {
            match self.bump() {
                None => bail!("missing closing '{delim}'"),
                Some('\\') => match self.bump() {
                    Some(c) if c == delim => s.push(c),
                    Some('n') if delim != 'n' => s.push_str("\\n"),
                    Some(c) => {
                        s.push('\\');
                        s.push(c);
                    }
                    None => bail!("missing closing '{delim}'"),
                },
                Some(c) if c == delim => return Ok(s),
                Some(c) => s.push(c),
            }
        }
    }

    fn subst(&mut self) -> Result<Op> {
        let delim = match self.bump() {
            Some(c) if c != '\\' && c != '\n' && c != ' ' => c,
            _ => bail!("'s' needs a delimiter, like s/old/new/"),
        };
        let pat = self.delimited(delim)?;
        let raw_repl = self.delimited(delim)?;
        let (mut global, mut ci, mut print, mut nth) = (false, false, false, 1usize);
        loop {
            match self.peek() {
                Some('g') => global = true,
                Some('i') | Some('I') => ci = true,
                Some('p') => print = true,
                Some(c) if c.is_ascii_digit() => {
                    nth = self.number()?.context("expected a number")?;
                    if nth == 0 {
                        bail!("the s flag number starts at 1");
                    }
                    continue;
                }
                _ => break,
            }
            self.pos += 1;
        }
        if pat.is_empty() {
            bail!("the pattern in s/// is empty");
        }
        Ok(Op::Subst {
            re: build_regex(&pat, ci)?,
            repl: convert_replacement(&raw_repl),
            global,
            nth,
            print,
        })
    }

    fn translit(&mut self) -> Result<Op> {
        let delim = self
            .bump()
            .context("'y' needs a delimiter, like y/abc/xyz/")?;
        let from: Vec<char> = unescape(&self.delimited(delim)?).chars().collect();
        let to: Vec<char> = unescape(&self.delimited(delim)?).chars().collect();
        if from.len() != to.len() {
            bail!(
                "y/// needs the same number of characters on both sides ({} vs {})",
                from.len(),
                to.len()
            );
        }
        Ok(Op::Translit(from.into_iter().zip(to).collect()))
    }

    /// `i text` / `i\text` / `i\` + newline + text: runs to the end of the line.
    fn text_arg(&mut self) -> Result<String> {
        if self.peek() == Some('\\') {
            self.pos += 1;
            if self.peek() == Some('\n') {
                self.pos += 1;
            }
        }
        self.skip_space(false);
        let mut s = String::new();
        while let Some(c) = self.peek() {
            if c == '\n' {
                break;
            }
            self.pos += 1;
            if c == '\\' {
                match self.bump() {
                    Some('n') => s.push('\n'),
                    Some('t') => s.push('\t'),
                    Some(o) => s.push(o),
                    None => s.push('\\'),
                }
            } else {
                s.push(c);
            }
        }
        Ok(s)
    }
}

fn build_regex(pat: &str, case_insensitive: bool) -> Result<Regex> {
    RegexBuilder::new(pat)
        .case_insensitive(case_insensitive)
        .build()
        .with_context(|| format!("invalid regex '{pat}'"))
}

/// Turns sed's replacement syntax into the regex crate's: `&` → the whole
/// match, `\1` → group 1, `\&` → a literal `&`, `\n`/`\t` → newline/tab.
/// `$1` and `${name}` already work; a `$` that isn't a group stays literal.
fn convert_replacement(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        match c {
            '&' => out.push_str("${0}"),
            '\\' if i + 1 < chars.len() => {
                i += 1;
                match chars[i] {
                    d @ '0'..='9' => {
                        out.push_str("${");
                        out.push(d);
                        out.push('}');
                    }
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    '$' => out.push_str("$$"),
                    o => out.push(o),
                }
            }
            '$' => {
                let next = chars.get(i + 1).copied();
                let is_group =
                    next.is_some_and(|n| n.is_ascii_alphanumeric() || n == '_' || n == '{');
                if is_group {
                    out.push('$');
                } else {
                    out.push_str("$$");
                }
            }
            _ => out.push(c),
        }
        i += 1;
    }
    out
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        if c == '\\' {
            match it.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some(o) => out.push(o),
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(script: &str, text: &str) -> String {
        Script::parse(&[script.to_string()])
            .unwrap()
            .run(text, false)
            .text
    }

    #[test]
    fn substitute_first_global_nth_and_groups() {
        assert_eq!(run("s/a/X/", "aaa\n"), "Xaa\n");
        assert_eq!(run("s/a/X/g", "aaa\n"), "XXX\n");
        assert_eq!(run("s/a/X/2", "aaa\n"), "aXa\n");
        assert_eq!(
            run(r"s/(\w+) (\w+)/\2 \1/", "hello world\n"),
            "world hello\n"
        );
        assert_eq!(run("s/o+/[&]/g", "foo bo\n"), "f[oo] b[o]\n");
        assert_eq!(run("s/x/$5/", "x\n"), "\n");
        assert_eq!(run("s/cost/$ 9/", "cost\n"), "$ 9\n");
        assert_eq!(run("s|/usr|/opt|", "/usr/bin\n"), "/opt/bin\n");
        assert_eq!(run("s/HELLO/bye/i", "Hello\n"), "bye\n");
    }

    #[test]
    fn addresses_ranges_and_negation() {
        let t = "a\nb\nc\nd\n";
        assert_eq!(run("2d", t), "a\nc\nd\n");
        assert_eq!(run("$d", t), "a\nb\nc\n");
        assert_eq!(run("2,3d", t), "a\nd\n");
        assert_eq!(run("/b/,/c/d", t), "a\nd\n");
        assert_eq!(run("1,+1d", t), "c\nd\n");
        assert_eq!(run("2!d", t), "b\n");
        assert_eq!(run("/^[bc]$/s/$/!/", t), "a\nb!\nc!\nd\n");
        assert_eq!(run("3,1d", t), "a\nb\nd\n");
    }

    #[test]
    fn insert_append_change_translit_quit() {
        let t = "a\nb\n";
        assert_eq!(run("1i top", t), "top\na\nb\n");
        assert_eq!(run("$a end", t), "a\nb\nend\n");
        assert_eq!(run("/a/c changed", t), "changed\nb\n");
        assert_eq!(run("1,2c both", t), "both\n");
        assert_eq!(run("y/ab/AB/", t), "A\nB\n");
        assert_eq!(run("1q", t), "a\n");
        assert_eq!(run("$a end", "a\nb"), "a\nb\nend\n");
    }

    #[test]
    fn keeps_crlf_and_missing_final_newline() {
        assert_eq!(run("2s/a/b/", "a\r\na\r\n"), "a\r\nb\r\n");
        assert_eq!(run("s/a/b/g", "a\na"), "b\nb");
        assert_eq!(run("1i x", "a\r\n"), "x\r\na\r\n");
    }

    #[test]
    fn quiet_print_and_multiple_commands() {
        let s = Script::parse(&["/b/p".to_string()]).unwrap();
        assert_eq!(s.run("a\nb\nc\n", true).text, "b\n");
        assert_eq!(run("s/a/1/; s/b/2/", "ab\n"), "12\n");
        let s = Script::parse(&["s/a/1/".into(), "s/b/2/".into()]).unwrap();
        assert_eq!(s.run("ab\n", false).text, "12\n");
    }

    #[test]
    fn counts_changed_lines() {
        let s = Script::parse(&["s/a/b/".to_string()]).unwrap();
        assert_eq!(s.run("a\nx\na\n", false).changed_lines, 2);
        assert_eq!(s.run("x\n", false).changed_lines, 0);
    }

    #[test]
    fn rejects_bad_scripts() {
        let huge = "9".repeat(40);
        let too_big = [
            format!("{huge}d"),
            format!("s/a/b/{huge}"),
            format!("1,+{huge}d"),
        ];
        let plain = ["", "s/a/b", "z", "y/ab/c/", "0d", "s//x/", "!d", "s/(/x/"];
        for bad in too_big.iter().map(String::as_str).chain(plain) {
            assert!(Script::parse(&[bad.to_string()]).is_err(), "{bad}");
        }
    }
}
