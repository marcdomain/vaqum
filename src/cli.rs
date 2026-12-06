use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "vaqum",
    bin_name = "vaqum",
    version,
    about = "Compress, encrypt and share files; search, replace and pick columns in them (even inside archives); diff, dedupe and shred.",
    long_about = None,
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Subcommand)]
pub enum Command {
    /// Compress one or more files/directories into a .vqm archive
    Compress(CompressArgs),
    /// Decompress a .vqm archive (older .vaqum files work too)
    Decompress(DecompressArgs),
    /// List the files inside an archive without extracting it
    #[command(visible_alias = "ls")]
    List(ListArgs),
    /// Securely overwrite and delete a file or directory
    Shred(ShredArgs),
    /// Show stats about a .vqm archive (without fully decompressing it),
    /// or about a plain file or directory
    Info(InfoArgs),
    /// Compare two files, directories, or .vqm archives (any mix)
    Diff(DiffArgs),
    /// Find and report duplicate files in a directory tree
    Dedupe(DedupeArgs),
    /// Search names and text in files, folders and archives
    Search(SearchArgs),
    /// Find and replace text, or add/delete lines, in files and folders
    /// (shows a diff first; --write applies)
    Replace(ReplaceArgs),
    /// Pick columns, filter rows, and total up text and CSV data
    Fields(FieldsArgs),
    /// Create your personal key (for archives sent to you, and for signing)
    Keygen(KeygenArgs),
    /// Print your public key, to share with people who send you archives
    Pubkey(PubkeyArgs),
    /// Add, change or remove the passphrase protecting your key
    Passphrase(PassphraseArgs),
    /// Sign an archive, so recipients can check who made it
    Sign(SignArgs),
    /// Check an archive's signature against the sender's public key
    Verify(VerifyArgs),
    /// Keep app secrets (.env values) encrypted, safe to commit to git
    Secrets(SecretsArgs),
    /// Run a command with the secrets from a secrets file as environment
    /// variables (never written to disk in plain text)
    Run(RunArgs),
    /// Print (or install) a shell completion script
    Completions(CompletionsArgs),
    /// Manage persisted defaults and profiles (~/.config/vaqum/config.toml)
    Config(ConfigArgs),
}

#[derive(Parser)]
pub struct ConfigArgs {
    #[command(subcommand)]
    pub action: ConfigAction,
}

#[derive(Subcommand)]
pub enum ConfigAction {
    /// Print the resolved config (file merged over built-in defaults)
    Show,
    /// Print the config file's location
    Path,
    /// Write a starter config file, with everything commented out
    Init,
}

#[derive(Parser)]
pub struct CompletionsArgs {
    /// Shell to generate completions for (auto-detected from $SHELL with
    /// --install if omitted)
    #[arg(required_unless_present = "install")]
    pub shell: Option<clap_complete::Shell>,

    /// Write the script to this shell's standard user completions
    /// directory instead of printing it to stdout
    #[arg(long)]
    pub install: bool,
}

#[derive(Parser)]
pub struct CompressArgs {
    /// File(s) and/or directory(-ies) to compress into one archive. Use
    /// `-` to read a single file's contents from stdin
    #[arg(required = true, num_args = 1..)]
    pub paths: Vec<PathBuf>,

    /// Output path (default: <input>.vqm; required when compressing
    /// more than one path). Use `-` to write the archive to stdout (the
    /// default when the input is `-`)
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Compression level, 1-22 (zstd scale); default 9, unless overridden
    /// by a config default/profile
    #[arg(short = 'l', long, value_parser = clap::value_parser!(u8).range(1..=22))]
    pub level: Option<u8>,

    /// Use LZMA/xz max-compression mode instead of zstd (slower, smaller)
    #[arg(long)]
    pub max: bool,

    /// Apply a named profile from the config file (see `vaqum config`)
    #[arg(long)]
    pub profile: Option<String>,

    /// Number of threads to use (default: all cores). Each uses about
    /// 50 MB of memory at the default level, so this also caps memory
    #[arg(short, long)]
    pub threads: Option<usize>,

    /// Compress a directory recursively
    #[arg(short, long)]
    pub recursive: bool,

    /// Enable deduplication across files in a directory
    #[arg(long)]
    pub dedup: bool,

    /// Skip paths matching this name/pattern when compressing a directory
    /// (repeatable). End it with `/` to exclude a directory (and its
    /// contents); without, it excludes a file. Also read from a
    /// `.vaqumignore` file at each directory's root
    #[arg(long = "exclude", value_name = "PATTERN")]
    pub exclude: Vec<String>,

    /// Show estimated ratio without writing output
    #[arg(long)]
    pub dry_run: bool,

    /// Show per-file stats
    #[arg(short, long)]
    pub verbose: bool,

    /// Encrypt the output (ChaCha20-Poly1305, prompts for a password)
    #[arg(short, long, conflicts_with = "key_file")]
    pub encrypt: bool,

    /// Encrypt the output using this file's bytes as the key material,
    /// instead of a password
    #[arg(long)]
    pub key_file: Option<PathBuf>,

    /// Encrypt for a person instead of with a password: their `vqm1…`
    /// public key, or a file containing it (repeatable; each recipient can
    /// open the archive with their own key)
    #[arg(long = "to", value_name = "PUBKEY", conflicts_with_all = ["encrypt", "key_file"])]
    pub to: Vec<String>,

    /// Sign the archive with your key (writes <archive>.minisig). Uses your
    /// default identity unless a path is given
    #[arg(long, value_name = "IDENTITY", num_args = 0..=1, require_equals = true)]
    pub sign: Option<Option<PathBuf>>,

    /// Suppress the progress bar (also auto-suppressed when not attached
    /// to a terminal, e.g. piped or redirected)
    #[arg(short, long)]
    pub quiet: bool,

    /// Skip the leak check (the warning about credentials such as .env
    /// files, private keys or API tokens in what you're compressing)
    #[arg(long)]
    pub no_secret_check: bool,
}

#[derive(Parser)]
pub struct DecompressArgs {
    /// .vqm archive to decompress (`-` reads it from stdin)
    pub path: PathBuf,

    /// Output location (default: current dir). Use `-` to write to stdout:
    /// a single-file archive's contents, or a directory archive's raw tar
    /// stream (e.g. `vaqum decompress a.vqm -o - | tar x`)
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Extract only matching paths (repeatable). A directory extracts
    /// everything inside it. Wildcards work like .gitignore: `*.rs` matches
    /// at any depth, `docs/**/*.md` matches the path. Paths are as
    /// `vaqum list` shows them
    #[arg(long = "only", value_name = "PATH")]
    pub only: Vec<String>,

    /// Show extra output (e.g. the decompressed size)
    #[arg(short, long)]
    pub verbose: bool,

    /// Checksum-verify output matches original hash
    #[arg(long)]
    pub verify: bool,

    /// Decrypt using this file's bytes as the key material, instead of a
    /// password prompt
    #[arg(long)]
    pub key_file: Option<PathBuf>,

    /// Your identity, for archives encrypted for you with --to (default:
    /// the one `vaqum keygen` saved)
    #[arg(short = 'i', long, value_name = "IDENTITY")]
    pub identity: Option<PathBuf>,

    /// Check the archive's signature against this sender's public key
    /// before extracting anything; refuse if it doesn't match
    #[arg(long, value_name = "PUBKEY")]
    pub from: Option<String>,

    /// Abort if the archive's compression ratio exceeds n:1
    #[arg(long, default_value_t = crate::bomb::DEFAULT_MAX_RATIO)]
    pub max_ratio: f64,

    /// Bypass the archive bomb ratio/disk-space safety check
    #[arg(long)]
    pub force: bool,

    /// Suppress the progress bar (also auto-suppressed when not attached
    /// to a terminal, e.g. piped or redirected)
    #[arg(short, long)]
    pub quiet: bool,
}

#[derive(Parser)]
#[command(
    after_help = "Note: multi-pass overwrite is best-effort, not forensic-grade. SSDs \
(wear-leveling, TRIM) and copy-on-write filesystems (APFS, btrfs, ZFS) can keep \
copies of the data in places the overwrite never touches, as can backups and \
snapshots. Full-disk encryption is the reliable protection."
)]
pub struct ShredArgs {
    /// File or directory to shred
    pub path: PathBuf,

    /// Shred a directory and its contents
    #[arg(short, long)]
    pub recursive: bool,

    /// Number of overwrite passes
    #[arg(short, long, default_value_t = 3)]
    pub passes: u32,

    /// Skip confirmation (for scripts/automation)
    #[arg(short = 'y', long)]
    pub yes: bool,

    /// Show what would be shredded, without doing it
    #[arg(long)]
    pub dry_run: bool,

    /// Suppress the overwrite progress bar (also auto-suppressed when not
    /// attached to a terminal, e.g. piped or redirected)
    #[arg(short, long)]
    pub quiet: bool,
}

#[derive(Parser)]
pub struct ListArgs {
    /// .vqm, zip, or tar.gz archive to list (`-` reads a .vqm from stdin)
    pub path: PathBuf,

    /// Decrypt using this file's bytes as the key material, instead of a
    /// password prompt
    #[arg(long)]
    pub key_file: Option<PathBuf>,

    /// Your identity, for archives encrypted for you with --to
    #[arg(short = 'i', long, value_name = "IDENTITY")]
    pub identity: Option<PathBuf>,

    /// Print the listing as JSON
    #[arg(long)]
    pub json: bool,

    /// Suppress the progress bar
    #[arg(short, long)]
    pub quiet: bool,
}

#[derive(Parser)]
#[command(
    after_help = "Example:\n  vaqum secrets init\n  vaqum secrets set STRIPE_KEY\n  vaqum secrets add-member vqm1…teammate\n  vaqum run -- npm start"
)]
pub struct SecretsArgs {
    /// Secrets file
    #[arg(short = 'f', long, global = true, default_value = crate::secret_store::DEFAULT_FILE)]
    pub file: PathBuf,

    /// Your identity (default: your saved key, or $VAQUM_IDENTITY)
    #[arg(short = 'i', long, global = true)]
    pub identity: Option<PathBuf>,

    #[command(subcommand)]
    pub action: SecretsAction,
}

#[derive(Subcommand)]
pub enum SecretsAction {
    /// Create a new secrets file, with you as its first member
    Init {
        /// Also give these people access (their vqm1… public keys, or files)
        #[arg(long = "to", value_name = "PUBKEY")]
        members: Vec<String>,
    },
    /// Set a secret (asks for the value, or reads it from stdin)
    Set { name: String },
    /// Print a secret's value
    Get { name: String },
    /// List secret names (no key needed)
    List,
    /// Remove a secret
    Rm { name: String },
    /// Encrypt every NAME=value line of a plain .env file into the secrets file
    Import { path: PathBuf },
    /// Print all secrets as plain-text NAME=value lines
    Export,
    /// List the members who can open the file
    Members,
    /// Give someone access (their vqm1… public key, or a file containing it)
    AddMember { pubkey: String },
    /// Revoke someone's access and re-encrypt everything with a new key
    RemoveMember { pubkey: String },
}

#[derive(Parser)]
#[command(
    after_help = "Example:\n  vaqum run -- npm start\n  vaqum run -f prod.env.vqm -- ./deploy.sh"
)]
pub struct RunArgs {
    /// Secrets file
    #[arg(short = 'f', long, default_value = crate::secret_store::DEFAULT_FILE)]
    pub file: PathBuf,

    /// Your identity (default: your saved key, or $VAQUM_IDENTITY)
    #[arg(short = 'i', long)]
    pub identity: Option<PathBuf>,

    /// The command to run, after `--`
    #[arg(
        required = true,
        trailing_var_arg = true,
        allow_hyphen_values = true,
        value_name = "COMMAND"
    )]
    pub command: Vec<String>,
}

#[derive(Parser)]
pub struct KeygenArgs {
    /// Where to save the identity (default: ~/.config/vaqum/identity)
    #[arg(short, long)]
    pub output: Option<PathBuf>,

    /// Don't protect the key with a passphrase (for CI or other unattended
    /// use, where the key is kept in a secret store instead)
    #[arg(long)]
    pub no_passphrase: bool,
}

#[derive(Parser)]
pub struct PassphraseArgs {
    /// Identity to change (default: your saved one)
    #[arg(short = 'i', long)]
    pub identity: Option<PathBuf>,

    /// Remove the passphrase instead (leaves the key unprotected on disk)
    #[arg(long)]
    pub remove: bool,
}

#[derive(Parser)]
pub struct PubkeyArgs {
    /// Identity to show the public key of (default: your saved one)
    #[arg(short = 'i', long)]
    pub identity: Option<PathBuf>,
}

#[derive(Parser)]
pub struct SignArgs {
    /// Archive (or any file) to sign
    pub path: PathBuf,

    /// Identity to sign with (default: your saved one)
    #[arg(short = 'i', long)]
    pub identity: Option<PathBuf>,
}

#[derive(Parser)]
pub struct VerifyArgs {
    /// Archive (or any file) to check
    pub path: PathBuf,

    /// The sender's `vqm1…` public key, or a file containing it
    #[arg(long, value_name = "PUBKEY")]
    pub from: String,

    /// Signature file (default: <path>.minisig)
    #[arg(long)]
    pub signature: Option<PathBuf>,
}

#[derive(Parser)]
pub struct InfoArgs {
    /// .vqm archive, plain file, or directory to inspect
    pub path: PathBuf,
}

#[derive(Parser)]
#[command(
    after_help = "Exit codes (like the classic `diff`): 0 = identical, 1 = differences \
found, 2 = trouble (e.g. one side doesn't exist, or a file is being compared \
against a directory)."
)]
pub struct DiffArgs {
    /// First file, directory, or .vqm archive
    pub a: PathBuf,

    /// Second file, directory, or .vqm archive
    pub b: PathBuf,

    /// Show full unified diffs for every changed file, not just a summary
    /// (directories only; single-file diffs are always shown in full)
    #[arg(short, long)]
    pub verbose: bool,

    /// Write a self-contained HTML diff report to this file
    #[arg(long)]
    pub html: Option<PathBuf>,

    /// Open the HTML report in the default browser (writes one to a temp
    /// file first if --html wasn't given)
    #[arg(long)]
    pub open: bool,

    /// Open the diff in an editor's live, editable diff view instead of
    /// (or alongside) printing to the terminal. Runs `code --diff` by
    /// default (VS Code); override with $VAQUM_DIFF_EDITOR for another
    /// editor that supports the same `<editor> --diff <a> <b>` convention.
    /// For a plain file vs. a plain file this opens the real files
    /// directly, so edits save normally; a .vqm side is decompressed to
    /// a scratch copy first (noted on screen) since there's nothing on
    /// disk to edit. For directories, opens one diff tab per modified
    /// text file (capped, to avoid flooding the editor).
    #[arg(short, long)]
    pub editor: bool,
}

#[derive(Parser)]
pub struct DedupeArgs {
    /// Directory tree to scan for duplicate files
    pub path: PathBuf,

    /// List every duplicate group's paths, not just the summary
    #[arg(short, long)]
    pub verbose: bool,

    /// Replace duplicates with hardlinks to the first occurrence, reclaiming
    /// disk space without deleting anything
    #[arg(long)]
    pub link: bool,

    /// With --link, show what would be linked without changing anything
    #[arg(long)]
    pub dry_run: bool,

    /// Number of threads to use for hashing (default: all cores)
    #[arg(short, long)]
    pub threads: Option<usize>,

    /// Suppress the scanning progress bar (also auto-suppressed when not
    /// attached to a terminal, e.g. piped or redirected)
    #[arg(short, long)]
    pub quiet: bool,
}

/// Where `search`, `replace` and `fields` read from, besides the paths.
#[derive(clap::Args)]
pub struct InputArgs {
    /// Only read files matching this glob (repeatable): '*.rs',
    /// 'src/**/*.md'
    #[arg(short = 'g', long = "include", value_name = "GLOB")]
    pub include: Vec<String>,

    /// Skip files matching this glob, or folders with a trailing /
    /// (repeatable): 'target/', '*.min.js'
    #[arg(long, value_name = "GLOB")]
    pub exclude: Vec<String>,

    /// Also read inside archives (.vqm, zip, tar.gz) found in folders.
    /// An archive you name directly is always read inside
    #[arg(short = 'z', long)]
    pub archives: bool,

    /// Read everything: don't skip .git/.hg/.svn or honor .vaqumignore
    #[arg(long)]
    pub all: bool,

    /// Key file for password-encrypted archives
    #[arg(long, value_name = "FILE")]
    pub key_file: Option<PathBuf>,

    /// Your identity, for archives encrypted for you with --to
    #[arg(long, value_name = "IDENTITY")]
    pub identity: Option<PathBuf>,
}

#[derive(Parser)]
#[command(after_help = "Examples:\n  \
vaqum search TODO                     # names and lines containing TODO, here and below\n  \
vaqum search -w -C 2 parse src/       # whole word, 2 lines of context\n  \
vaqum search -l api_key backup.vqm    # which files inside an archive mention api_key\n  \
vaqum search -c -g '*.rs' unwrap      # how many times, per Rust file\n  \
vaqum search -E 'v\\d+\\.\\d+' -o docs/   # print just the matching text\n  \
cat app.log | vaqum search -v DEBUG -  # lines without DEBUG, from stdin\n\n\
Output: 'name     <path>' when a name matched, 'content  <path>:<line>: <text>' for a\n\
line (context lines use '-' instead of ':'). Files inside archives show as\n\
<archive>::<path>. Skips .git and what .vaqumignore lists (--all reads everything).\n\n\
Exit codes (like grep): 0 = at least one match, 1 = no matches, 2 = trouble.")]
pub struct SearchArgs {
    /// What to look for: plain text, or a regex with -E
    #[arg(value_name = "PATTERN")]
    pub pattern: Option<String>,

    /// Files, folders or archives to search (default: the current folder;
    /// `-` reads stdin)
    #[arg(value_name = "PATH")]
    pub paths: Vec<PathBuf>,

    /// Another pattern; a line matching any of them counts (repeatable).
    /// With -e, every positional argument is a path
    #[arg(short = 'e', long = "pattern", value_name = "PATTERN")]
    pub patterns: Vec<String>,

    /// Ignore upper/lower case
    #[arg(short, long)]
    pub ignore_case: bool,

    /// Treat patterns as regular expressions ('\d+', '(get|set)_\w+')
    #[arg(short = 'E', long)]
    pub regex: bool,

    /// Match whole words only ('cat' doesn't match 'concat')
    #[arg(short, long)]
    pub word: bool,

    /// Match whole lines only
    #[arg(short = 'x', long)]
    pub line: bool,

    /// Show lines that don't match
    #[arg(short = 'v', long)]
    pub invert: bool,

    /// Print how many lines match, per file
    #[arg(short, long, conflicts_with_all = ["files", "files_without_match", "only_matching"])]
    pub count: bool,

    /// Print only the names of files with a match
    #[arg(short = 'l', long, conflicts_with_all = ["files_without_match", "only_matching"])]
    pub files: bool,

    /// Print only the names of files without a match
    #[arg(short = 'L', long, conflicts_with = "only_matching")]
    pub files_without_match: bool,

    /// Print only the matching part of each line
    #[arg(short, long)]
    pub only_matching: bool,

    /// Lines of context to show after each match
    #[arg(short = 'A', long, value_name = "N")]
    pub after: Option<usize>,

    /// Lines of context to show before each match
    #[arg(short = 'B', long, value_name = "N")]
    pub before: Option<usize>,

    /// Lines of context before and after each match
    #[arg(short = 'C', long, value_name = "N")]
    pub context: Option<usize>,

    /// Stop after N matching lines in each file
    #[arg(short, long, value_name = "N")]
    pub max_count: Option<usize>,

    /// Print nothing; just exit 0 if anything matches
    #[arg(short, long)]
    pub quiet: bool,

    /// One JSON object per result (JSON Lines), for scripts
    #[arg(long, conflicts_with_all = ["count", "files", "files_without_match", "quiet"])]
    pub json: bool,

    /// Only match file/directory names, not file content
    #[arg(long, conflicts_with = "content_only")]
    pub names_only: bool,

    /// Only match file content, not file/directory names
    #[arg(long, conflicts_with = "names_only")]
    pub content_only: bool,

    /// Highlight matches
    #[arg(long, value_enum, default_value_t, value_name = "WHEN")]
    pub color: crate::text::ColorChoice,

    /// Number of threads to use for scanning file content (default: all
    /// cores)
    #[arg(short, long)]
    pub threads: Option<usize>,

    #[command(flatten)]
    pub input: InputArgs,
}

#[derive(Parser)]
#[command(
    override_usage = "vaqum replace [OPTIONS] <FIND> <WITH> [PATH]...\n       \
vaqum replace [OPTIONS] --delete <TEXT> [PATH]...\n       \
vaqum replace [OPTIONS] --script <SCRIPT> [PATH]...",
    after_help = "Examples:\n  \
vaqum replace colour color docs/            # preview every change as a diff\n  \
vaqum replace colour color docs/ --write    # then apply it\n  \
vaqum replace -w -i http https src/         # whole word, any case\n  \
vaqum replace -E '(\\w+)@old\\.com' '$1@new.com' users.csv\n  \
vaqum replace --delete DEBUG app.conf       # remove lines containing DEBUG\n  \
vaqum replace --keep ERROR app.log --stdout # keep only lines with ERROR\n  \
vaqum replace --add-after '[server]' 'port = 80' app.ini\n  \
vaqum replace --lines 1-5 --delete '' notes.md\n  \
echo 'a-b' | vaqum replace - _              # from stdin to stdout\n  \
vaqum replace --script 's/a/b/g; /^#/d' f   # sed-style script (see below)\n\n\
Nothing is written without --write: you see a diff first. Writes are atomic,\n\
keep file permissions, and --backup keeps the original (<file>.bak).\n\
Files inside archives can be previewed but not written. Binary files are skipped.\n\n\
--script takes sed-style commands separated by ';': s/old/new/[g][i][N],\n\
d (delete), p (print), q (quit), y/abc/xyz/, i/a/c TEXT (insert, append, change),\n\
with addresses: 5, $, /regex/, 5,10, /start/,/end/, 5,+2, and ! to negate.\n\n\
Exit codes: 0 = something changed (or would), 1 = nothing to change, 2 = trouble."
)]
pub struct ReplaceArgs {
    /// FIND and WITH (unless --delete, --keep, --add-*, or --script is
    /// used), then the files, folders or archives to change (default:
    /// stdin to stdout; `-` = stdin)
    #[arg(value_name = "ARGS")]
    pub args: Vec<String>,

    /// Treat FIND (and --delete/--keep/--where text) as a regular
    /// expression; WITH can use $1, ${name}
    #[arg(short = 'E', long)]
    pub regex: bool,

    /// Ignore upper/lower case when matching
    #[arg(short, long)]
    pub ignore_case: bool,

    /// Match whole words only
    #[arg(short, long)]
    pub word: bool,

    /// Replace only the first match on each line (default: every match)
    #[arg(long)]
    pub first: bool,

    /// Only change these lines: 7, 10-20, or 30- (to the end)
    #[arg(long, value_name = "RANGE")]
    pub lines: Option<String>,

    /// Only change lines containing this text
    #[arg(long = "where", value_name = "TEXT")]
    pub where_: Option<String>,

    /// Delete lines containing TEXT (with --lines and no TEXT: delete
    /// those lines)
    #[arg(long, value_name = "TEXT", num_args = 0..=1, default_missing_value = "")]
    pub delete: Option<String>,

    /// Keep only lines containing TEXT; delete the rest
    #[arg(long, value_name = "TEXT", conflicts_with = "delete")]
    pub keep: Option<String>,

    /// Add LINE before every line containing MATCH
    #[arg(long, num_args = 2, value_names = ["MATCH", "LINE"])]
    pub add_before: Option<Vec<String>>,

    /// Add LINE after every line containing MATCH
    #[arg(long, num_args = 2, value_names = ["MATCH", "LINE"])]
    pub add_after: Option<Vec<String>>,

    /// A sed-style script (repeatable; see below)
    #[arg(short = 's', long, value_name = "SCRIPT")]
    pub script: Vec<String>,

    /// With --script: print only lines the script prints (like sed -n)
    #[arg(short = 'n', long, requires = "script")]
    pub silent: bool,

    /// Apply the changes (default: show a diff of what would change)
    #[arg(long)]
    pub write: bool,

    /// With --write: keep each original as <file><SUFFIX>
    #[arg(long, value_name = "SUFFIX", num_args = 0..=1, default_missing_value = ".bak", requires = "write")]
    pub backup: Option<String>,

    /// Print the changed text instead of a diff (classic sed output)
    #[arg(long, conflicts_with = "write")]
    pub stdout: bool,

    /// Color the diff
    #[arg(long, value_enum, default_value_t, value_name = "WHEN")]
    pub color: crate::text::ColorChoice,

    #[command(flatten)]
    pub input: InputArgs,
}

#[derive(Parser)]
#[command(after_help = "Examples:\n  \
vaqum fields 1,3 access.log                     # columns 1 and 3 (split on spaces)\n  \
vaqum fields 2- -F: /etc/passwd                 # column 2 to the end, split on ':'\n  \
vaqum fields name,amount sales.csv              # columns by name (CSV and header detected)\n  \
vaqum fields name,amount sales.csv --where 'amount > 100' --to table\n  \
vaqum fields 'sum(amount), count() by region' sales.csv\n  \
vaqum fields 'avg($3), max($3) by $1' data.txt\n  \
vaqum fields '$3 > 100 { print $1, $3 * 1.2 }' data.txt   # awk-style rules\n  \
vaqum fields '/error/ { printf \"%-10s %s\\n\", $1, $NF }' app.log\n\n\
Columns: 1,3 · 2-4 · 2- · name,amount. Naming a column turns on the header row.\n\
Summaries: count() sum() avg() min() max() first() last() distinct(), then\n\
'by <columns>' and 'where <condition>'.\n\
Rules: [condition] [{ print …; printf …; next }], conditions like amount > 100,\n\
$1 == \"x\", /regex/, $2 ~ /^a/, &&, ||, !. Values: $1, $NF, NR, NF, FILENAME,\n\
names, numbers, \"text\", + - * / % ^, and length tolower toupper substr index\n\
int abs trim sprintf. Values compare as numbers when both look like numbers.")]
pub struct FieldsArgs {
    /// Columns to show (1,3 · 2- · name,amount), a summary
    /// ('sum(amount) by region'), or awk-style rules
    #[arg(value_name = "COLUMNS|PROGRAM")]
    pub program: String,

    /// Files, folders or archives to read (default: stdin)
    #[arg(value_name = "PATH")]
    pub paths: Vec<PathBuf>,

    /// Input separator: one character (':'), 'tab', or a regex ('[,;]').
    /// Default: spaces, or ',' for .csv and tab for .tsv files
    #[arg(short = 'F', long = "sep", value_name = "SEP")]
    pub sep: Option<String>,

    /// Parse CSV (quoted fields, commas and newlines inside quotes);
    /// automatic for .csv files
    #[arg(long)]
    pub csv: bool,

    /// The first line names the columns (automatic when you use names)
    #[arg(long, conflicts_with = "no_header")]
    pub header: bool,

    /// The first line is data, even for .csv files
    #[arg(long)]
    pub no_header: bool,

    /// Only use lines where this is true: 'amount > 100', '$2 == "paid"'
    #[arg(short, long = "where", value_name = "CONDITION")]
    pub where_: Option<String>,

    /// Output format (default: plain, or table for summaries)
    #[arg(long, value_enum, value_name = "FORMAT")]
    pub to: Option<crate::text::awk::OutFormat>,

    /// Output separator for plain output (default: a space)
    #[arg(short = 'O', long, value_name = "SEP", default_value = " ")]
    pub ofs: String,

    #[command(flatten)]
    pub input: InputArgs,
}
