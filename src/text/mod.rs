//! Text processing shared by `search` (grep), `replace` (sed) and
//! `fields` (awk): where the text comes from ([`input`]), how a sed
//! script runs ([`sed`]) and how a fields program runs ([`awk`]).

pub mod awk;
pub mod input;
pub mod sed;

use std::io::{self, BufRead, IsTerminal, Read};

use anyhow::Result;

/// `--color` choices.
#[derive(clap::ValueEnum, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorChoice {
    /// Color when writing to a terminal and NO_COLOR isn't set
    #[default]
    Auto,
    Always,
    Never,
}

impl ColorChoice {
    pub fn enabled(self) -> bool {
        match self {
            ColorChoice::Always => true,
            ColorChoice::Never => false,
            ColorChoice::Auto => {
                std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
                    && io::stdout().is_terminal()
            }
        }
    }
}

/// ANSI styling that collapses to plain text when color is off.
#[derive(Clone, Copy)]
pub struct Paint(pub bool);

impl Paint {
    fn wrap(self, code: &str, s: &str) -> String {
        if self.0 && !s.is_empty() {
            format!("\x1b[{code}m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }
    pub fn path(self, s: &str) -> String {
        self.wrap("35", s)
    }
    pub fn line_no(self, s: &str) -> String {
        self.wrap("32", s)
    }
    pub fn hit(self, s: &str) -> String {
        self.wrap("1;31", s)
    }
    pub fn dim(self, s: &str) -> String {
        self.wrap("2", s)
    }
    pub fn added(self, s: &str) -> String {
        self.wrap("32", s)
    }
    pub fn removed(self, s: &str) -> String {
        self.wrap("31", s)
    }
    pub fn hunk(self, s: &str) -> String {
        self.wrap("36", s)
    }
}

/// Bytes sniffed for a NUL to decide a file is binary (same as grep/git).
const SNIFF: usize = 8000;

/// Lines longer than this mark a file as not-really-text (e.g. a huge
/// minified blob), so streaming it can't exhaust memory.
pub const MAX_LINE: u64 = 16 * 1024 * 1024;

/// Whole files larger than this aren't loaded for `replace` / `fields`
/// previews; they're skipped with a warning.
pub const MAX_WHOLE_TEXT: u64 = 512 * 1024 * 1024;

/// Streams a text source line by line in constant memory. `each` gets the
/// 1-based line number and the line without its `\n` / `\r\n`, and
/// returns `false` to stop early. Returns `Ok(false)` without calling
/// `each` again once the source turns out not to be text (a NUL byte in
/// the first 8000 bytes, invalid UTF-8, or an absurdly long line).
pub fn for_each_line(
    reader: &mut dyn Read,
    mut each: impl FnMut(usize, &str) -> bool,
) -> Result<bool> {
    let mut reader = io::BufReader::with_capacity(256 * 1024, reader);
    if reader.fill_buf()?.iter().take(SNIFF).any(|&b| b == 0) {
        return Ok(false);
    }
    let mut line = Vec::new();
    let mut number = 0usize;
    loop {
        line.clear();
        let read = (&mut reader)
            .take(MAX_LINE + 1)
            .read_until(b'\n', &mut line)?;
        if read == 0 {
            return Ok(true);
        }
        if read as u64 > MAX_LINE {
            return Ok(false);
        }
        number += 1;
        let Ok(text) = std::str::from_utf8(&line) else {
            return Ok(false);
        };
        let text = text.strip_suffix('\n').unwrap_or(text);
        let text = text.strip_suffix('\r').unwrap_or(text);
        if !each(number, text) {
            return Ok(true);
        }
    }
}

/// Why a source couldn't be loaded as text.
pub enum NotText {
    Binary,
    TooLarge,
}

/// Reads a whole text source into memory, or says why it isn't text.
pub fn read_text(reader: &mut dyn Read) -> Result<std::result::Result<String, NotText>> {
    let mut bytes = Vec::new();
    reader.take(MAX_WHOLE_TEXT + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_WHOLE_TEXT {
        return Ok(Err(NotText::TooLarge));
    }
    if bytes.iter().take(SNIFF).any(|&b| b == 0) {
        return Ok(Err(NotText::Binary));
    }
    Ok(String::from_utf8(bytes).map_err(|_| NotText::Binary))
}
