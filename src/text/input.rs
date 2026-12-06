//! Where `search`, `replace` and `fields` read text from: files, folders
//! (walked, honoring `.vaqumignore`, `--exclude` and `--include`), stdin,
//! and the files inside archives (`.vqm`, zip, tar.gz), read straight out
//! of the archive and never extracted to disk.
//!
//! A file inside an archive is shown as `<archive>::<path inside>`, e.g.
//! `backup.vqm::backup/src/main.rs`.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use flate2::read::GzDecoder;
use globset::{Glob, GlobSet, GlobSetBuilder};

use crate::archive::{self, KeyOptions};
use crate::dedup::{MANIFEST_ENTRY, Manifest, OBJECTS_DIR};
use crate::exclude::ExcludeSet;
use crate::foreign::{self, ForeignFormat};
use crate::format::{self, EntryType};
use crate::util::{is_stdio, to_posix_path};

/// Folders version control keeps its internals in; skipped unless `--all`.
const VCS_DIRS: [&str; 3] = [".git", ".hg", ".svn"];

/// Separator between an archive's path and a file inside it.
pub const ARCHIVE_SEP: &str = "::";

/// Shared input flags (see `InputArgs` in cli.rs).
pub struct Options<'a> {
    pub include: &'a [String],
    pub exclude: &'a [String],
    /// Don't skip `.git`-style folders or honor `.vaqumignore`.
    pub all: bool,
    /// Also look inside archives found while walking a folder.
    pub archives: bool,
    pub key_file: Option<&'a Path>,
    pub identity: Option<&'a Path>,
}

impl Options<'_> {
    fn keys(&self) -> KeyOptions<'_> {
        KeyOptions {
            key_file: self.key_file,
            identity: self.identity,
        }
    }
}

/// One thing to read.
pub enum Target {
    Stdin,
    File {
        path: PathBuf,
        shown: String,
    },
    Archive {
        path: PathBuf,
        /// Named on the command line (may prompt for a password), rather
        /// than found while walking (encrypted ones are skipped then,
        /// unless a key was given).
        explicit: bool,
    },
}

impl Target {
    pub fn shown(&self) -> String {
        match self {
            Target::Stdin => "(stdin)".to_string(),
            Target::File { shown, .. } => shown.clone(),
            Target::Archive { path, .. } => path.display().to_string(),
        }
    }
}

/// `--include` globs: a pattern without `/` matches a file name at any
/// depth (`*.rs`), one with `/` matches the path (`src/**/*.rs`).
pub struct Include(Option<GlobSet>);

impl Include {
    pub fn new(patterns: &[String]) -> Result<Self> {
        if patterns.is_empty() {
            return Ok(Self(None));
        }
        let mut b = GlobSetBuilder::new();
        for p in patterns {
            let glob = |s: &str| Glob::new(s).with_context(|| format!("invalid --include '{p}'"));
            b.add(glob(p)?);
            if !p.contains('/') {
                b.add(glob(&format!("**/{p}"))?);
            }
        }
        Ok(Self(Some(b.build()?)))
    }

    pub fn allows(&self, rel_posix: &str) -> bool {
        self.0.as_ref().is_none_or(|s| s.is_match(rel_posix))
    }
}

/// Expands command-line paths into targets, in a stable order. Folders
/// are walked; an archive named directly is always read inside.
pub fn targets(paths: &[PathBuf], opts: &Options) -> Result<Vec<Target>> {
    let mut out = Vec::new();
    for path in paths {
        if is_stdio(path) {
            out.push(Target::Stdin);
            continue;
        }
        let meta = std::fs::metadata(path)
            .with_context(|| format!("'{}' does not exist", path.display()))?;
        if meta.is_file() {
            if is_archive(path)? {
                out.push(Target::Archive {
                    path: path.clone(),
                    explicit: true,
                });
            } else {
                out.push(Target::File {
                    path: path.clone(),
                    shown: path.display().to_string(),
                });
            }
            continue;
        }
        walk(path, opts, &mut out)?;
    }
    Ok(out)
}

/// Every entry under `root` (itself included), folders too, that the
/// skip rules allow, as `(path, is_dir)`, sorted. `--include` applies to
/// files only.
pub fn walk_entries(root: &Path, opts: &Options) -> Result<Vec<(PathBuf, bool)>> {
    let include = Include::new(opts.include)?;
    let excludes = if opts.all {
        ExcludeSet::build(Path::new("/nonexistent-vaqum-root"), opts.exclude)?
    } else {
        ExcludeSet::build(root, opts.exclude)?
    };
    let mut found = Vec::new();
    let walker = walkdir::WalkDir::new(root).into_iter().filter_entry(|e| {
        if e.depth() == 0 {
            return true;
        }
        if e.file_type().is_dir()
            && !opts.all
            && VCS_DIRS
                .iter()
                .any(|d| e.file_name() == std::ffi::OsStr::new(d))
        {
            return false;
        }
        !excludes.excludes(root, e)
    });
    for entry in walker {
        let entry = match entry {
            Ok(e) => e,
            Err(err) => {
                eprintln!("warning: {err}");
                continue;
            }
        };
        let is_dir = entry.file_type().is_dir();
        if !is_dir && !entry.file_type().is_file() {
            continue;
        }
        if !is_dir {
            let rel = entry.path().strip_prefix(root).unwrap_or(entry.path());
            if !include.allows(&to_posix_path(rel)) {
                continue;
            }
        }
        found.push((entry.into_path(), is_dir));
    }
    found.sort();
    Ok(found)
}

fn walk(root: &Path, opts: &Options, out: &mut Vec<Target>) -> Result<()> {
    for (path, is_dir) in walk_entries(root, opts)? {
        if is_dir {
            continue;
        }
        if opts.archives && is_archive(&path).unwrap_or(false) {
            out.push(Target::Archive {
                path,
                explicit: false,
            });
        } else {
            let shown = path.display().to_string();
            out.push(Target::File { path, shown });
        }
    }
    Ok(())
}

/// Whether `path` is an archive vaqum can read inside.
pub fn is_archive(path: &Path) -> Result<bool> {
    Ok(format::is_vaqum_file(path)? || foreign::detect(path)?.is_some())
}

/// Calls `each(shown, reader)` for every regular file inside the archive
/// at `path` whose path passes `include`, in archive order. Encrypted
/// archives found while walking (not `explicit`) are skipped with a note
/// unless a key was given, so a walk never stops to ask for a password.
pub fn each_archive_file(
    path: &Path,
    explicit: bool,
    opts: &Options,
    each: &mut dyn FnMut(&str, &mut dyn Read) -> Result<()>,
) -> Result<()> {
    let include = Include::new(opts.include)?;
    let all = opts.all;
    // The same skip rules as on disk: --include, and .git-style folders.
    let include = move |rel: &str| {
        include.allows(rel) && (all || !rel.split('/').any(|c| VCS_DIRS.contains(&c)))
    };
    let shown_archive = path.display().to_string();
    let label = |inner: &str| format!("{shown_archive}{ARCHIVE_SEP}{inner}");

    if format::is_vaqum_file(path)? {
        let src = archive::open_vaqum(path)?;
        let header = src.header;
        let locked = header.encrypted || !header.recipients.is_empty();
        if locked && !explicit && opts.key_file.is_none() && opts.identity.is_none() {
            eprintln!(
                "note: skipping encrypted archive {shown_archive} (name it directly, or pass --key-file / --identity)"
            );
            return Ok(());
        }
        let mut payload = archive::decoded_payload(src.reader, &header, opts.keys())?;
        if header.entry_type == EntryType::File {
            if include(&header.name) {
                each(&label(&header.name), &mut payload)?;
            }
            return Ok(());
        }
        let mut tar = tar::Archive::new(payload);
        if !header.dedup {
            for entry in tar.entries().context("failed to read archive contents")? {
                let mut entry = entry.context("failed to read an archive entry")?;
                if !entry.header().entry_type().is_file() {
                    continue;
                }
                let rel = archive::normalize(&to_posix_path(&entry.path()?));
                if rel.is_empty() || !include(&rel) {
                    continue;
                }
                each(&label(&archive::display_path(&header, &rel)), &mut entry)?;
            }
            return Ok(());
        }
        // Dedup archives hold content objects first and the manifest naming
        // them last: park objects in a private temp folder, then read the
        // files in manifest order.
        let temp = tempfile::TempDir::new().context("failed to create a temp directory")?;
        let mut manifest: Option<Manifest> = None;
        for entry in tar.entries().context("failed to read archive contents")? {
            let mut entry = entry.context("failed to read an archive entry")?;
            let rel = archive::normalize(&to_posix_path(&entry.path()?));
            if rel == MANIFEST_ENTRY {
                let mut bytes = Vec::new();
                entry.read_to_end(&mut bytes)?;
                manifest =
                    Some(serde_json::from_slice(&bytes).context("failed to parse dedup manifest")?);
            } else if let Some(hash) = rel.strip_prefix(&format!("{OBJECTS_DIR}/")) {
                if !archive::is_object_hash(hash) {
                    bail!("dedup archive has a malformed object name '{hash}'");
                }
                let mut f = File::create(temp.path().join(hash))?;
                io::copy(&mut entry, &mut f)?;
            }
        }
        let manifest = manifest.context("dedup archive is missing its manifest")?;
        let mut files: Vec<_> = manifest.files.iter().collect();
        files.sort_by(|a, b| a.path.cmp(&b.path));
        for f in files {
            let rel = archive::normalize(&f.path);
            if !include(&rel) || !archive::is_object_hash(&f.hash) {
                continue;
            }
            let mut obj = File::open(temp.path().join(&f.hash))
                .with_context(|| format!("dedup archive is missing the content of {rel}"))?;
            each(&label(&archive::display_path(&header, &rel)), &mut obj)?;
        }
        return Ok(());
    }

    match foreign::detect(path)? {
        Some(ForeignFormat::Zip) => {
            let file = File::open(path)?;
            let mut zip = zip::ZipArchive::new(file)
                .with_context(|| format!("failed to read zip archive {shown_archive}"))?;
            for i in 0..zip.len() {
                let mut entry = zip.by_index(i)?;
                if entry.is_dir() || entry.is_symlink() {
                    continue;
                }
                let rel =
                    archive::normalize(&entry.name().context("zip entry has an unreadable name")?);
                if rel.is_empty() || !include(&rel) {
                    continue;
                }
                each(&label(&rel), &mut entry)?;
            }
            Ok(())
        }
        Some(ForeignFormat::TarGz) => {
            let mut tar = tar::Archive::new(GzDecoder::new(File::open(path)?));
            for entry in tar.entries()? {
                let mut entry = entry?;
                if !entry.header().entry_type().is_file() {
                    continue;
                }
                let rel = archive::normalize(&to_posix_path(&entry.path()?));
                if rel.is_empty() || !include(&rel) {
                    continue;
                }
                each(&label(&rel), &mut entry)?;
            }
            Ok(())
        }
        None => bail!("'{shown_archive}' is not a .vqm, zip, or tar.gz archive"),
    }
}

/// Opens a plain-file or stdin target for reading.
pub fn open(target: &Target) -> Result<Box<dyn Read>> {
    match target {
        Target::Stdin => Ok(Box::new(io::stdin().lock())),
        Target::File { path, .. } => {
            Ok(Box::new(File::open(path).with_context(|| {
                format!("failed to read {}", path.display())
            })?))
        }
        Target::Archive { .. } => unreachable!("archives are read with each_archive_file"),
    }
}
