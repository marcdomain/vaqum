//! `vaqum search`: grep for files, folders and archives.
//!
//! Matches file/folder names and lines of text. Results are tagged so a
//! `name` hit (the path itself matched) is never confused with a
//! `content` hit (a line inside the file matched). Files inside archives
//! are searched in place, without extracting anything.
//!
//! Exit codes follow grep: 0 = matches found, 1 = none, 2 = trouble.

use std::collections::VecDeque;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use regex::{Regex, RegexBuilder};
use serde_json::json;

use crate::cli::SearchArgs;
use crate::text::input::{self, ARCHIVE_SEP, Options, Target};
use crate::text::{Paint, for_each_line};

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    NamesOnly,
    ContentOnly,
    Both,
}

/// How lines are reported.
#[derive(Clone, Copy, PartialEq)]
enum Report {
    Lines,
    OnlyMatching,
    Count,
    Files,
    FilesWithout,
    Quiet,
}

struct Cfg {
    re: Regex,
    invert: bool,
    before: usize,
    after: usize,
    max: Option<usize>,
    report: Report,
}

enum Line {
    Match {
        no: usize,
        text: String,
        spans: Vec<(usize, usize)>,
    },
    Context {
        no: usize,
        text: String,
    },
    Gap,
}

struct Scan {
    lines: Vec<Line>,
    selected: usize,
}

struct FileResult {
    shown: String,
    /// `None`: not text (binary, invalid UTF-8, …).
    scan: Option<Scan>,
}

pub fn run(args: SearchArgs) -> Result<bool> {
    let mut paths = args.paths.clone();
    let mut patterns = args.patterns.clone();
    if patterns.is_empty() {
        patterns.push(
            args.pattern
                .clone()
                .context("give a pattern to search for, like: vaqum search TODO src/")?,
        );
    } else if let Some(p) = &args.pattern {
        paths.insert(0, PathBuf::from(p));
    }
    if paths.is_empty() {
        paths.push(PathBuf::from("."));
    }
    if patterns.iter().any(String::is_empty) {
        bail!("the pattern is empty");
    }

    let re = build_regex(
        &patterns,
        args.regex,
        args.ignore_case,
        args.word,
        args.line,
    )?;
    let context = args.context.unwrap_or(0);
    let report = if args.quiet {
        Report::Quiet
    } else if args.files {
        Report::Files
    } else if args.files_without_match {
        Report::FilesWithout
    } else if args.count {
        Report::Count
    } else if args.only_matching {
        Report::OnlyMatching
    } else {
        Report::Lines
    };
    let content_flags = args.invert
        || args.count
        || args.files
        || args.files_without_match
        || args.only_matching
        || args.after.is_some()
        || args.before.is_some()
        || args.context.is_some()
        || args.max_count.is_some();
    if args.names_only && content_flags {
        bail!(
            "--names-only can't be combined with options about lines (-v, -c, -l, -L, -o, -A/-B/-C, -m)"
        );
    }
    let mode = if args.names_only {
        Mode::NamesOnly
    } else if args.content_only || content_flags {
        Mode::ContentOnly
    } else {
        Mode::Both
    };
    let cfg = Cfg {
        re,
        invert: args.invert,
        before: args.before.unwrap_or(context),
        after: args.after.unwrap_or(context),
        max: args.max_count,
        report,
    };
    let paint = Paint(args.color.enabled() && !args.json);
    let opts = Options {
        include: &args.input.include,
        exclude: &args.input.exclude,
        all: args.input.all,
        archives: args.input.archives,
        key_file: args.input.key_file.as_deref(),
        identity: args.input.identity.as_deref(),
    };

    // Names: files and folders as walked, plus files inside archives.
    let mut name_hits: Vec<String> = Vec::new();
    if mode != Mode::ContentOnly {
        for path in &paths {
            if crate::util::is_stdio(path) {
                continue;
            }
            if !path.exists() {
                bail!("'{}' does not exist", path.display());
            }
            if path.is_file() {
                if name_matches(&cfg.re, path) {
                    name_hits.push(path.display().to_string());
                }
                continue;
            }
            for (p, _) in input::walk_entries(path, &opts)? {
                if name_matches(&cfg.re, &p) {
                    name_hits.push(p.display().to_string());
                }
            }
        }
    }

    let targets = input::targets(&paths, &opts)?;
    let threads = args.threads.unwrap_or_else(|| {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
    });

    // Content: plain files in parallel, then stdin and archives in order.
    let mut results: Vec<Vec<FileResult>> = (0..targets.len()).map(|_| Vec::new()).collect();
    if mode != Mode::NamesOnly {
        let file_idx: Vec<usize> = targets
            .iter()
            .enumerate()
            .filter(|(_, t)| matches!(t, Target::File { .. }))
            .map(|(i, _)| i)
            .collect();
        let pool = crate::util::build_thread_pool(Some(threads))?;
        let bar = crate::progress::counter(args.quiet || args.json, "Searching");
        let scanned: Vec<(usize, FileResult)> = pool.install(|| {
            use rayon::prelude::*;
            file_idx
                .par_iter()
                .inspect(|_| bar.inc(1))
                .filter_map(|&i| {
                    let t = &targets[i];
                    match input::open(t).and_then(|mut r| scan(&mut *r, &cfg)) {
                        Ok(scan) => Some((
                            i,
                            FileResult {
                                shown: t.shown(),
                                scan,
                            },
                        )),
                        Err(err) => {
                            eprintln!("warning: skipping {}: {err:#}", t.shown());
                            None
                        }
                    }
                })
                .collect()
        });
        bar.finish_and_clear();
        for (i, r) in scanned {
            results[i].push(r);
        }
    }
    for (i, t) in targets.iter().enumerate() {
        match t {
            Target::Stdin if mode != Mode::NamesOnly => {
                let scanned = scan(&mut io::stdin().lock(), &cfg)?;
                results[i].push(FileResult {
                    shown: t.shown(),
                    scan: scanned,
                });
            }
            Target::Archive { path, explicit } => {
                let mut each = |shown: &str, r: &mut dyn Read| -> Result<()> {
                    if mode != Mode::ContentOnly {
                        let inner = shown.rsplit(ARCHIVE_SEP).next().unwrap_or(shown);
                        let base = inner.rsplit('/').next().unwrap_or(inner);
                        if cfg.re.is_match(base) {
                            name_hits.push(shown.to_string());
                        }
                    }
                    if mode != Mode::NamesOnly {
                        results[i].push(FileResult {
                            shown: shown.to_string(),
                            scan: scan(r, &cfg)?,
                        });
                    }
                    Ok(())
                };
                if let Err(err) = input::each_archive_file(path, *explicit, &opts, &mut each) {
                    if *explicit {
                        return Err(err.context(format!("failed to search {}", path.display())));
                    }
                    eprintln!("warning: skipping {}: {err:#}", path.display());
                }
            }
            _ => {}
        }
    }

    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    let found = print(
        &mut out,
        &args,
        &cfg,
        paint,
        &name_hits,
        results.into_iter().flatten(),
        &paths,
    )?;
    out.flush()?;
    Ok(found)
}

fn name_matches(re: &Regex, path: &Path) -> bool {
    path.file_name()
        .map(|n| re.is_match(&n.to_string_lossy()))
        .unwrap_or(false)
}

fn build_regex(
    patterns: &[String],
    regex: bool,
    ci: bool,
    word: bool,
    line: bool,
) -> Result<Regex> {
    let alts: Vec<String> = patterns
        .iter()
        .map(|p| if regex { p.clone() } else { regex::escape(p) })
        .collect();
    let mut pat = if alts.len() == 1 {
        alts[0].clone()
    } else {
        format!("(?:{})", alts.join(")|(?:"))
    };
    if word {
        pat = format!(r"\b(?:{pat})\b");
    }
    if line {
        pat = format!("^(?:{pat})$");
    }
    RegexBuilder::new(&pat)
        .case_insensitive(ci)
        .build()
        .with_context(|| format!("invalid regex: {}", patterns.join(" | ")))
}

/// Scans one text source: matching lines, context and counts.
fn scan(reader: &mut dyn Read, cfg: &Cfg) -> Result<Option<Scan>> {
    let mut lines = Vec::new();
    let mut selected = 0usize;
    let mut before: VecDeque<(usize, String)> = VecDeque::new();
    let mut after_left = 0usize;
    let mut last_out: Option<usize> = None;
    let keep_lines = matches!(cfg.report, Report::Lines | Report::OnlyMatching);
    let stop_at_first = matches!(
        cfg.report,
        Report::Files | Report::FilesWithout | Report::Quiet
    );
    let mut done = false;

    let is_text = for_each_line(reader, |no, text| {
        let hit = cfg.re.is_match(text) != cfg.invert;
        if done {
            // Past -m: only trailing context remains.
            if after_left > 0 && !hit {
                lines.push(Line::Context {
                    no,
                    text: text.to_string(),
                });
                last_out = Some(no);
                after_left -= 1;
                return true;
            }
            return false;
        }
        if hit {
            selected += 1;
            if keep_lines {
                // `--` separates groups only when context is shown (as grep).
                let with_context = cfg.before > 0 || cfg.after > 0;
                if !with_context {
                } else if let (Some(last), Some((first_before, _))) = (last_out, before.front()) {
                    if *first_before > last + 1 {
                        lines.push(Line::Gap);
                    }
                } else if let Some(last) = last_out
                    && no > last + 1
                {
                    lines.push(Line::Gap);
                }
                for (bno, btext) in before.drain(..) {
                    lines.push(Line::Context {
                        no: bno,
                        text: btext,
                    });
                }
                let spans = if cfg.invert {
                    Vec::new()
                } else {
                    cfg.re
                        .find_iter(text)
                        .map(|m| (m.start(), m.end()))
                        .collect()
                };
                lines.push(Line::Match {
                    no,
                    text: text.to_string(),
                    spans,
                });
                last_out = Some(no);
                after_left = cfg.after;
            }
            if stop_at_first {
                return false;
            }
            if cfg.max.is_some_and(|m| selected >= m) {
                done = true;
                return after_left > 0;
            }
        } else if keep_lines {
            if after_left > 0 {
                lines.push(Line::Context {
                    no,
                    text: text.to_string(),
                });
                last_out = Some(no);
                after_left -= 1;
            } else if cfg.before > 0 {
                before.push_back((no, text.to_string()));
                if before.len() > cfg.before {
                    before.pop_front();
                }
            }
        }
        true
    })?;
    Ok(is_text.then_some(Scan { lines, selected }))
}

/// Trims a line for display, shifting highlight spans to match.
fn trimmed(text: &str, spans: &[(usize, usize)]) -> (String, Vec<(usize, usize)>) {
    let lead = text.len() - text.trim_start().len();
    let t = text.trim();
    let spans = spans
        .iter()
        .filter_map(|&(s, e)| {
            let s = s.saturating_sub(lead).min(t.len());
            let e = e.saturating_sub(lead).min(t.len());
            (e > s).then_some((s, e))
        })
        .collect();
    (t.to_string(), spans)
}

fn highlight(text: &str, spans: &[(usize, usize)], paint: Paint) -> String {
    if !paint.0 || spans.is_empty() {
        return text.to_string();
    }
    let mut out = String::new();
    let mut last = 0;
    for &(s, e) in spans {
        if s < last {
            continue;
        }
        out.push_str(&text[last..s]);
        out.push_str(&paint.hit(&text[s..e]));
        last = e;
    }
    out.push_str(&text[last..]);
    out
}

fn print(
    out: &mut dyn Write,
    args: &SearchArgs,
    cfg: &Cfg,
    paint: Paint,
    names: &[String],
    results: impl Iterator<Item = FileResult>,
    paths: &[PathBuf],
) -> Result<bool> {
    let mut found = !names.is_empty();
    let mut listed_without = false;
    let mut content_lines = 0usize;
    let plain_report = matches!(cfg.report, Report::Lines | Report::OnlyMatching);

    if args.json {
        for n in names {
            writeln!(out, "{}", json!({"type": "name", "path": n}))?;
        }
    } else if plain_report {
        for n in names {
            writeln!(out, "name     {}", paint.path(n))?;
        }
    } else if cfg.report != Report::Quiet {
        for n in names {
            writeln!(out, "{n}")?;
        }
    }

    for r in results {
        let Some(scan) = r.scan else { continue };
        let shown = &r.shown;
        if scan.selected > 0 {
            found = true;
        }
        match cfg.report {
            Report::Quiet => {}
            Report::Files => {
                if scan.selected > 0 {
                    writeln!(out, "{}", paint.path(shown))?;
                }
            }
            Report::FilesWithout => {
                // Like GNU grep: success means a file was listed.
                if scan.selected == 0 {
                    writeln!(out, "{}", paint.path(shown))?;
                    listed_without = true;
                }
            }
            Report::Count => {
                if scan.selected > 0 {
                    writeln!(out, "{}:{}", paint.path(shown), scan.selected)?;
                }
            }
            Report::Lines | Report::OnlyMatching => {
                for line in &scan.lines {
                    match line {
                        Line::Gap => {
                            if !args.json {
                                writeln!(out, "{}", paint.dim("--"))?;
                            }
                        }
                        Line::Context { no, text } => {
                            if cfg.report == Report::OnlyMatching {
                                continue;
                            }
                            if args.json {
                                writeln!(
                                    out,
                                    "{}",
                                    json!({"type": "context", "path": shown, "line": no, "text": text})
                                )?;
                            } else {
                                writeln!(
                                    out,
                                    "         {}{}{} {}",
                                    paint.path(shown),
                                    paint.dim("-"),
                                    paint.line_no(&format!("{no}-")),
                                    text.trim()
                                )?;
                            }
                        }
                        Line::Match { no, text, spans } => {
                            content_lines += 1;
                            if args.json {
                                let subs: Vec<_> = spans
                                    .iter()
                                    .map(|&(s, e)| json!({"start": s, "end": e, "text": &text[s..e]}))
                                    .collect();
                                writeln!(
                                    out,
                                    "{}",
                                    json!({"type": "match", "path": shown, "line": no, "text": text, "matches": subs})
                                )?;
                            } else if cfg.report == Report::OnlyMatching {
                                for &(s, e) in spans {
                                    writeln!(
                                        out,
                                        "content  {}:{}: {}",
                                        paint.path(shown),
                                        paint.line_no(&no.to_string()),
                                        paint.hit(&text[s..e])
                                    )?;
                                }
                            } else {
                                let (t, sp) = trimmed(text, spans);
                                writeln!(
                                    out,
                                    "content  {}:{}: {}",
                                    paint.path(shown),
                                    paint.line_no(&no.to_string()),
                                    highlight(&t, &sp, paint)
                                )?;
                            }
                        }
                    }
                }
            }
        }
    }

    if plain_report && !args.json {
        let total = names.len() + content_lines;
        if total == 0 {
            let where_ = paths
                .iter()
                .map(|p| {
                    if crate::util::is_stdio(p) {
                        "stdin".to_string()
                    } else {
                        p.display().to_string()
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(out, "(no matches in {where_})")?;
        } else {
            writeln!(
                out,
                "\n{total} match{} ({} file{} by name, {} line{} of content)",
                if total == 1 { "" } else { "es" },
                names.len(),
                if names.len() == 1 { "" } else { "s" },
                content_lines,
                if content_lines == 1 { "" } else { "s" },
            )?;
        }
    }
    if cfg.report == Report::FilesWithout {
        return Ok(listed_without);
    }
    Ok(found)
}
