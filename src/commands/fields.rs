//! `vaqum fields`: awk for text and CSV, with plain column picking
//! (`fields 1,3`, `fields name,amount`), summaries
//! (`fields 'sum(amount) by region'`) and awk-style rules.
//!
//! CSV is detected from a `.csv` file name (with its first line as the
//! header, and CSV output); naming a column turns the header on anywhere.

use std::io::{self, IsTerminal, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::cli::FieldsArgs;
use crate::text::awk::{Filter, OutFormat, Program, RunOpts, Runner, Splitter};
use crate::text::for_each_line;
use crate::text::input::{self, Options, Target};

pub fn run(args: FieldsArgs) -> Result<()> {
    let prog = match Program::columns_shorthand(&args.program) {
        Some(cols) => Program::columns(cols),
        None => Program::parse(&args.program).context("couldn't read the program")?,
    };
    let filter = args
        .where_
        .as_deref()
        .map(Filter::parse)
        .transpose()
        .context("couldn't read --where")?;

    let mut paths = args.paths.clone();
    if paths.is_empty() {
        if io::stdin().is_terminal() {
            bail!("give a file to read, like: vaqum fields 1,3 data.txt (or pipe text in)");
        }
        paths.push(PathBuf::from("-"));
    }

    let kind = data_kind(&paths);
    let csv = args.csv
        || (kind == Kind::Csv && args.sep.as_deref().is_none_or(|s| s.chars().count() == 1));
    let sep = args
        .sep
        .clone()
        .or_else(|| (kind == Kind::Tsv).then(|| "\t".to_string()));
    let splitter = Splitter::new(sep.as_deref(), csv)?;
    let names_used = prog.uses_names() || filter.as_ref().is_some_and(Filter::uses_names);
    let header = !args.no_header && (args.header || names_used || kind != Kind::Text);
    let to = args.to.or_else(|| {
        // CSV in, CSV out, so `fields name,amount sales.csv > out.csv` works.
        (!prog.is_summary() && kind == Kind::Csv && !prog.uses_printf()).then_some(OutFormat::Csv)
    });

    let opts = RunOpts {
        splitter,
        header,
        ofs: args.ofs.clone(),
        to,
        filter,
    };
    let stdout = io::stdout();
    let out = io::BufWriter::new(stdout.lock());
    let mut runner = Runner::new(&prog, opts, Box::new(out))?;

    let input_opts = Options {
        include: &args.input.include,
        exclude: &args.input.exclude,
        all: args.input.all,
        archives: args.input.archives,
        key_file: args.input.key_file.as_deref(),
        identity: args.input.identity.as_deref(),
    };
    let targets = input::targets(&paths, &input_opts)?;
    let single = targets.len() == 1;
    for t in &targets {
        match t {
            Target::Archive { path, explicit } => {
                let mut each = |shown: &str, r: &mut dyn Read| feed(&mut runner, shown, r, false);
                input::each_archive_file(path, *explicit, &input_opts, &mut each)
                    .with_context(|| format!("failed to read {}", path.display()))?;
            }
            _ => {
                let mut r = input::open(t)?;
                feed(&mut runner, &t.shown(), &mut *r, single)?;
            }
        }
    }
    runner.finish()
}

fn feed(runner: &mut Runner, shown: &str, r: &mut dyn Read, explicit: bool) -> Result<()> {
    runner.start_input(shown)?;
    let mut err = None;
    let is_text = for_each_line(r, |_, line| match runner.line(line) {
        Ok(()) => true,
        Err(e) => {
            err = Some(e);
            false
        }
    })?;
    if let Some(e) = err {
        return Err(e);
    }
    if !is_text && explicit {
        eprintln!("note: skipping {shown}: not a text file");
    }
    Ok(())
}

#[derive(PartialEq, Clone, Copy)]
enum Kind {
    Text,
    Csv,
    Tsv,
}

/// CSV/TSV when every named file has that extension.
fn data_kind(paths: &[PathBuf]) -> Kind {
    let ext = |p: &Path| {
        p.extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default()
    };
    let exts: Vec<String> = paths.iter().map(|p| ext(p)).collect();
    if !exts.is_empty() && exts.iter().all(|e| e == "csv") {
        Kind::Csv
    } else if !exts.is_empty() && exts.iter().all(|e| e == "tsv") {
        Kind::Tsv
    } else {
        Kind::Text
    }
}
