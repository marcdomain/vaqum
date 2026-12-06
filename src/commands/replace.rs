//! `vaqum replace`: sed for files, folders and archives, with a preview.
//!
//! The everyday forms are plain arguments (`replace old new docs/`,
//! `--delete TODO`, `--add-after MATCH LINE`); `--script` takes full
//! sed-style scripts. Nothing is written without `--write`: by default
//! you get a colored diff of what would change. Writes are atomic and keep
//! file permissions; `--backup` keeps the originals.
//!
//! Exit codes: 0 = something changed (or would), 1 = nothing to change,
//! 2 = trouble.

use std::fs;
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use regex::{Regex, RegexBuilder};
use similar::TextDiff;

use crate::cli::ReplaceArgs;
use crate::text::input::{self, Options, Target};
use crate::text::sed::{Cmd, Scope, Script};
use crate::text::{NotText, Paint, read_text};
use crate::util::{AtomicFile, is_stdio, set_unix_mode, unix_mode};

struct Change {
    shown: String,
    /// Where to write (plain files only).
    path: Option<PathBuf>,
    before: String,
    after: String,
    lines: usize,
}

pub fn run(args: ReplaceArgs) -> Result<bool> {
    let (script, mut paths) = build(&args)?;
    let print_mode = args.stdout || args.silent || script.is_print_only();
    if paths.is_empty() {
        if io::stdin().is_terminal() {
            bail!(
                "give files or folders to change, like: vaqum replace old new docs/ (or pipe text in)"
            );
        }
        paths.push(PathBuf::from("-"));
    }
    let opts = Options {
        include: &args.input.include,
        exclude: &args.input.exclude,
        all: args.input.all,
        archives: args.input.archives,
        key_file: args.input.key_file.as_deref(),
        identity: args.input.identity.as_deref(),
    };
    let targets = input::targets(&paths, &opts)?;
    if args.write
        && let Some(Target::Archive { path, .. }) =
            targets.iter().find(|t| matches!(t, Target::Archive { .. }))
    {
        bail!(
            "can't write inside the archive {} yet: decompress it, run replace on the files, and compress again (or preview without --write)",
            path.display()
        );
    }

    let paint = Paint(args.color.enabled());
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    let quiet = args.silent;
    let mut changes: Vec<Change> = Vec::new();
    let mut skipped_large = Vec::new();

    let mut handle =
        |shown: String, path: Option<PathBuf>, r: &mut dyn Read, explicit: bool| -> Result<()> {
            let text = match read_text(r)? {
                Ok(t) => t,
                Err(NotText::TooLarge) => {
                    skipped_large.push(shown);
                    return Ok(());
                }
                Err(NotText::Binary) => {
                    if explicit {
                        eprintln!("note: skipping {shown}: not a text file");
                    }
                    return Ok(());
                }
            };
            let outcome = script.run(&text, quiet);
            changes.push(Change {
                shown,
                path,
                before: text,
                after: outcome.text,
                lines: outcome.changed_lines,
            });
            Ok(())
        };

    let single = targets.len() == 1;
    for t in &targets {
        match t {
            Target::Stdin => {
                let mut stdin = io::stdin().lock();
                handle(t.shown(), None, &mut stdin, true)?;
            }
            Target::File { path, shown } => {
                let mut f = fs::File::open(path)
                    .with_context(|| format!("failed to read {}", path.display()))?;
                handle(shown.clone(), Some(path.clone()), &mut f, single)?;
            }
            Target::Archive { path, explicit } => {
                let mut each =
                    |shown: &str, r: &mut dyn Read| handle(shown.to_string(), None, r, false);
                input::each_archive_file(path, *explicit, &opts, &mut each)
                    .with_context(|| format!("failed to read {}", path.display()))?;
            }
        }
    }
    for s in &skipped_large {
        eprintln!("warning: skipping {s}: larger than 512 MiB");
    }

    // Stdin, and --stdout / print-only scripts: classic sed output.
    let from_stdin = paths.iter().all(|p| is_stdio(p));
    if print_mode || from_stdin {
        for c in &changes {
            out.write_all(c.after.as_bytes())?;
        }
        out.flush()?;
        return Ok(changes.iter().any(|c| c.before != c.after));
    }

    let changed: Vec<&Change> = changes.iter().filter(|c| c.before != c.after).collect();
    let total_lines: usize = changed.iter().map(|c| c.lines).sum();
    if changed.is_empty() {
        writeln!(out, "Nothing to change.")?;
        out.flush()?;
        return Ok(false);
    }

    if !args.write {
        for c in &changed {
            write_diff(&mut out, &c.shown, &c.before, &c.after, paint)?;
        }
        writeln!(
            out,
            "\n{} file{} would change ({} line{}). Run again with --write to apply.",
            changed.len(),
            plural(changed.len()),
            total_lines,
            plural(total_lines)
        )?;
        out.flush()?;
        return Ok(true);
    }

    for c in &changed {
        let path = c
            .path
            .as_ref()
            .expect("archives are refused before writing");
        write_file(path, &c.after, args.backup.as_deref())
            .with_context(|| format!("failed to write {}", c.shown))?;
        writeln!(
            out,
            "changed  {} ({} line{})",
            paint.path(&c.shown),
            c.lines,
            plural(c.lines)
        )?;
    }
    writeln!(
        out,
        "\nChanged {} file{} ({} line{}).",
        changed.len(),
        plural(changed.len()),
        total_lines,
        plural(total_lines)
    )?;
    out.flush()?;
    Ok(true)
}

fn plural(n: usize) -> &'static str {
    if n == 1 { "" } else { "s" }
}

/// Builds the script from the flags, and says which positional arguments
/// are paths.
fn build(args: &ReplaceArgs) -> Result<(Script, Vec<PathBuf>)> {
    let line_edits = args.delete.is_some()
        || args.keep.is_some()
        || args.add_before.is_some()
        || args.add_after.is_some();
    let all_paths = || args.args.iter().map(PathBuf::from).collect::<Vec<_>>();
    let re = |text: &str| pattern(text, args.regex, args.ignore_case, args.word);

    if !args.script.is_empty() {
        if line_edits || args.lines.is_some() || args.where_.is_some() || args.first {
            bail!(
                "--script can't be combined with --delete, --keep, --add-*, --lines, --where or --first (put it all in the script)"
            );
        }
        return Ok((Script::parse(&args.script)?, all_paths()));
    }

    let lines = args.lines.as_deref().map(parse_lines).transpose()?;
    if line_edits {
        if args.where_.is_some() || args.first {
            bail!(
                "--where and --first apply to FIND/WITH replacements, not to --delete/--keep/--add-*"
            );
        }
        let mut cmds = Vec::new();
        if let Some(t) = &args.delete {
            let scope = match (t.is_empty(), lines) {
                (true, Some((a, b))) => Scope::Lines(a, b),
                (true, None) => {
                    bail!("--delete needs text to match, or --lines to say which lines")
                }
                (false, None) => Scope::Matching(re(t)?, false),
                (false, Some(_)) => {
                    bail!("use either --delete TEXT or --delete with --lines, not both")
                }
            };
            cmds.push(Cmd::delete(scope));
        } else if lines.is_some() && args.keep.is_none() {
            bail!(
                "--lines with --add-before/--add-after isn't supported; match the line by its text instead"
            );
        }
        if let Some(t) = &args.keep {
            if lines.is_some() {
                bail!("--keep can't be combined with --lines");
            }
            cmds.push(Cmd::delete(Scope::Matching(re(t)?, true)));
        }
        if let Some(v) = &args.add_before {
            cmds.push(Cmd::insert_before(
                Scope::Matching(re(&v[0])?, false),
                v[1].clone(),
            ));
        }
        if let Some(v) = &args.add_after {
            cmds.push(Cmd::insert_after(
                Scope::Matching(re(&v[0])?, false),
                v[1].clone(),
            ));
        }
        return Ok((Script::new(cmds), all_paths()));
    }

    if args.args.len() < 2 {
        bail!("give what to find and what to replace it with, like: vaqum replace old new docs/");
    }
    let find = &args.args[0];
    let with = &args.args[1];
    if find.is_empty() {
        bail!("FIND is empty");
    }
    let template = if args.regex {
        regex_template(with)
    } else {
        with.replace('$', "$$")
    };
    let scope = match (lines, &args.where_) {
        (Some(_), Some(_)) => bail!("use either --lines or --where, not both"),
        (Some((a, b)), None) => Scope::Lines(a, b),
        (None, Some(w)) => Scope::Matching(re(w)?, false),
        (None, None) => Scope::All,
    };
    let cmd = Cmd::replace(re(find)?, template, !args.first, scope);
    let paths = args.args[2..].iter().map(PathBuf::from).collect();
    Ok((Script::new(vec![cmd]), paths))
}

fn pattern(text: &str, regex: bool, ci: bool, word: bool) -> Result<Regex> {
    let mut p = if regex {
        text.to_string()
    } else {
        regex::escape(text)
    };
    if word {
        p = format!(r"\b(?:{p})\b");
    }
    RegexBuilder::new(&p)
        .case_insensitive(ci)
        .build()
        .with_context(|| format!("invalid regex '{text}'"))
}

/// `7`, `10-20`, `30-`.
fn parse_lines(s: &str) -> Result<(usize, Option<usize>)> {
    let bad = || anyhow::anyhow!("--lines takes 7, 10-20 or 30- (to the end), not '{s}'");
    let (a, b) = match s.split_once('-') {
        Some((a, b)) => (a.trim(), Some(b.trim())),
        None => (s.trim(), None),
    };
    let a: usize = a.parse().map_err(|_| bad())?;
    if a == 0 {
        bail!("line numbers start at 1");
    }
    let b = match b {
        None => Some(a),
        Some("") => None,
        Some(b) => {
            let b: usize = b.parse().map_err(|_| bad())?;
            if b < a {
                bail!("--lines {s}: the end comes before the start");
            }
            Some(b)
        }
    };
    Ok((a, b))
}

/// WITH for regex mode: `$1`/`${name}` as the regex crate reads them, plus
/// `\1`; `$1abc` means group 1 then "abc", and a lone `$` stays literal.
fn regex_template(with: &str) -> String {
    let chars: Vec<char> = with.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if (c == '$' || c == '\\') && chars.get(i + 1).is_some_and(|d| d.is_ascii_digit()) {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_ascii_digit() {
                j += 1;
            }
            out.push_str("${");
            out.extend(&chars[i + 1..j]);
            out.push('}');
            i = j;
            continue;
        }
        if c == '$' {
            match chars.get(i + 1) {
                Some('{') => out.push('$'),
                Some(n) if n.is_ascii_alphabetic() || *n == '_' => out.push('$'),
                _ => out.push_str("$$"),
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

fn write_diff(
    out: &mut dyn Write,
    shown: &str,
    before: &str,
    after: &str,
    paint: Paint,
) -> Result<()> {
    let diff = TextDiff::from_lines(before, after);
    let text = diff
        .unified_diff()
        .context_radius(2)
        .header(shown, shown)
        .to_string();
    for line in text.lines() {
        let styled = if line.starts_with("+++") || line.starts_with("---") {
            paint.path(line)
        } else if line.starts_with("@@") {
            paint.hunk(line)
        } else if line.starts_with('+') {
            paint.added(line)
        } else if line.starts_with('-') {
            paint.removed(line)
        } else {
            line.to_string()
        };
        writeln!(out, "{styled}")?;
    }
    Ok(())
}

/// Atomically replaces `path`'s contents (following a symlink to the real
/// file), keeping its permissions; optionally keeps a backup first.
fn write_file(path: &Path, text: &str, backup: Option<&str>) -> Result<()> {
    let real = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mode = unix_mode(&real);
    if let Some(suffix) = backup {
        let mut name = real.as_os_str().to_owned();
        name.push(suffix);
        fs::copy(&real, PathBuf::from(&name))
            .with_context(|| format!("failed to back up {}", real.display()))?;
    }
    let mut f = AtomicFile::create(&real)?;
    f.file().write_all(text.as_bytes())?;
    set_unix_mode(f.temp_path(), mode)?;
    f.commit()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn templates_and_line_ranges() {
        assert_eq!(regex_template("$1@new.com"), "${1}@new.com");
        assert_eq!(regex_template(r"\2-\1"), "${2}-${1}");
        assert_eq!(regex_template("$1abc"), "${1}abc");
        assert_eq!(regex_template("cost: $"), "cost: $$");
        assert_eq!(regex_template("${name}"), "${name}");
        assert_eq!(parse_lines("7").unwrap(), (7, Some(7)));
        assert_eq!(parse_lines("10-20").unwrap(), (10, Some(20)));
        assert_eq!(parse_lines("30-").unwrap(), (30, None));
        assert!(parse_lines("0").is_err());
        assert!(parse_lines("9-3").is_err());
        assert!(parse_lines("x").is_err());
    }
}
