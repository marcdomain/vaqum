# vaqum

[![CI](https://github.com/marcdomain/vaqum/actions/workflows/ci.yml/badge.svg)](https://github.com/marcdomain/vaqum/actions/workflows/ci.yml)

Losslessly compress files 5x faster and 12% smaller output than zip/gzip at defaults (optionally encrypted), decompress them, diff (displayed on editor or HTML report), search, find and replace, and pick columns in files and inside archives, find duplicates, and securely shred them — from the command line.

![vaqum demo](demo.gif)

## Features

| Feature | Command | Highlights |
| --- | --- | --- |
| Compression | `compress` | Lossless, levels 1–22 (`--max`), multithreaded, bundles multiple files/dirs into one archive, `--dedup`, `--exclude` / `.vaqumignore`, `--dry-run` |
| Encryption | `compress -e` / `--key-file` | ChaCha20-Poly1305 with an Argon2id-derived password or keyfile; only the salt is stored |
| Encrypt for a person | `keygen`, `compress --to` | No shared password: encrypt with someone's `vqm1…` public key, for one or many recipients |
| Signatures | `sign`, `verify`, `compress --sign`, `decompress --from` | Prove who made an archive and that it wasn't changed (minisign format) |
| Browser viewer | [marcdomain.github.io/vaqum](https://marcdomain.github.io/vaqum/) | Recipients without vaqum can open `.vqm` archives (including password-protected ones) in their browser; nothing is uploaded |
| App secrets | `secrets`, `run` | An encrypted `.env` that's safe to commit (readable names, encrypted values, per-member access); `vaqum run` hands secrets to your app as environment variables, never written to disk |
| Leak check | `compress` | Warns before you pack `.env` files, SSH keys, or AWS/GitHub/Stripe/OpenAI tokens (never prints them) |
| Decompression | `decompress` | Auto-detects encryption, `--verify`, extract just some paths with `--only` (wildcards like `'*.rs'` work), also reads `.zip` and `.tar.gz`/`.tgz` |
| Listing | `list` / `ls` | See what's inside an archive (`.vqm`, zip, tar.gz) without extracting it; `--json` for scripts |
| Pipes | `-` for stdin/stdout | `cat data.csv \| vaqum compress - > data.vqm`, `vaqum decompress backup.vqm -o - \| tar x` |
| Bomb protection | `decompress` | Refuses implausible expansion ratios (>1000:1 by default) or archives exceeding free disk space; tune with `--max-ratio`, bypass with `--force` |
| Search (grep) | `search` | Names and lines in files, folders and **inside archives** (no extracting): whole words, invert, counts, file lists, only-matching, context lines, multiple patterns, globs, JSON, highlighting |
| Find and replace (sed) | `replace` | `replace old new docs/`: preview as a diff, `--write` to apply (atomic, keeps permissions, `--backup`); delete, keep, or add lines; regex groups; line ranges; full sed-style scripts with `--script` |
| Columns and totals (awk) | `fields` | `fields 1,3 file`, `fields name,amount sales.csv` (CSV and header detected), `--where 'amount > 100'`, summaries like `'sum(amount) by region'`, awk-style rules with `printf`; plain, CSV, TSV, JSON or table output |
| Diff | `diff` | Files, dirs, or `.vqm` archives in any mix; terminal unified diff, offline side-by-side HTML report (`--html` / `--open`), or editor split view (`-e`) |
| Duplicate finder | `dedupe` | Finds duplicate files, optionally replaces them with hardlinks (`--link`), multithreaded |
| Secure delete | `shred` | Multi-pass overwrite (`-p`), recursive, `--dry-run`; best-effort on SSDs and copy-on-write filesystems (see `shred --help`) |
| Inspection | `info` | Archive compression stats, or size/checksum/timestamps for plain files and dirs |
| Config & profiles | `config` | Persisted defaults in `config.toml` with `[defaults]`, `[compress]`, and named `[profile.<name>]` sections |
| Shell completions | `completions` | bash, zsh, fish, PowerShell, elvish; `--install` writes to the standard user directory |
| Progress bars | all long-running commands | Shown on interactive terminals, auto-hidden when piped, `-q` to silence |
| Cross-platform | — | macOS (Intel, Apple Silicon), Linux (x64, ARM64, static builds that run on any distro), Windows (x64, ARM64), Android/Termux; via npm, shell/PowerShell installers, or Cargo |

## Install

```sh
npm i -g @marcdomain/vaqum                        # macOS / Linux / Windows
curl -fsSL https://raw.githubusercontent.com/marcdomain/vaqum/main/install.sh | sh   # macOS / Linux, no deps
irm https://raw.githubusercontent.com/marcdomain/vaqum/main/install.ps1 | iex        # Windows, no deps
cargo install --path .                            # from source
```

What's new in each version: [releases](https://github.com/marcdomain/vaqum/releases) and [CHANGELOG.md](https://github.com/marcdomain/vaqum/blob/main/CHANGELOG.md).

## Usage

```sh
vaqum compress <path>... [-o out] [-l 1-22] [--max] [-t threads] [-r] [--dedup] [--exclude <pattern>] [--profile <name>] [--dry-run] [-v] [-e] [--key-file <f>] [-q]
vaqum decompress <archive.vqm|.zip|.tar.gz|-> [-o dir|-] [--only <path>]... [-v] [--verify] [--key-file <f>] [--max-ratio <n>] [--force] [-q]
vaqum list <archive> [--json] [--key-file <f>] [-i identity] [-q]   # alias: ls
vaqum keygen [-o identity] [--no-passphrase]                        # your personal key (passphrase-protected)
vaqum passphrase [-i identity] [--remove]                           # add, change or remove its passphrase
vaqum pubkey [-i identity]                                          # print your public key to share
vaqum sign <archive> [-i identity]                                  # writes <archive>.minisig
vaqum verify <archive> --from <pubkey>
vaqum secrets <init|set|get|list|rm|import|export|members|add-member|remove-member> [-f file]
vaqum run [-f file] -- <command>                                    # run with secrets as env vars
vaqum search <pattern> [path]... [-i] [-E] [-w] [-v] [-c] [-l] [-o] [-C n] [-g glob] [--json]   # grep
vaqum replace <find> <with> [path]... [--write] [-E] [-w] [--lines 5-9]   # sed; also --delete, --keep, --add-after, --script
vaqum fields <columns|program> [path]... [-F sep] [--where cond] [--to table|csv|json]   # awk
vaqum diff <a> <b> [--html report.html] [--open] [-e|--editor] [-v]   # files, dirs, or .vqm archives, any mix
vaqum dedupe <dir> [--link] [--dry-run] [-t threads] [-v] [-q]        # find (and optionally hardlink) duplicate files
vaqum shred <path> [-r] [-p passes] [-y] [--dry-run] [-q]
vaqum info <path>
vaqum completions <bash|zsh|fish|powershell|elvish> [--install]
vaqum config <show|path|init>
```

Run `vaqum <command> --help` for full flag documentation.

`config` manages `compress`'s persisted defaults at `~/.config/vaqum/config.toml` (`%APPDATA%\vaqum\config.toml` on Windows): `config init` writes a starter file, `config show` prints what's currently resolved, `config path` prints the file's location. A `[defaults]` block applies to every compress; `[compress]` overrides it for compress specifically; a named `[profile.<name>]` overrides both when selected with `compress --profile <name>`. Command-line flags always win over all three.

`info` inspects a `.vqm` archive (detected by content, not extension) and shows its compression stats; given a plain file or directory instead, it shows size, checksum (files only), and created/modified timestamps.

`decompress` and `info` also read `.zip` and `.tar.gz`/`.tgz` archives (detected by content), as a convenience so you don't need another tool installed just to open something sent to you. This is one-way: vaqum's own format stays the only supported *output* — there's no `compress --zip` or similar.

`completions` prints a shell completion script to stdout; `--install` writes it straight to that shell's standard user completions directory instead (auto-detected from `$SHELL` if you omit the shell name) and prints any one-line rc-file addition still needed to load it — it never edits your shell config itself.

`compress` accepts more than one file/directory at once, bundling them into a single archive; `-o` is then required to name it, e.g. `vaqum compress a.txt notes/ -r -o bundle.vqm`.

Archives use the `.vqm` extension. Archives from older versions named `.vaqum` still open in every command, because vaqum recognizes its archives by their contents, not their name.

`list` (alias `ls`) shows the files inside an archive, with sizes, without extracting anything; `--json` prints the same as JSON. It reads `.vqm` (including encrypted and `--dedup` archives), `.zip`, and `.tar.gz`.

`decompress --only <path>` extracts just that file or folder (repeatable; a folder extracts everything inside it), using the paths `list` shows. Wildcards work like `.gitignore`: `--only '*.rs'` matches by name at any depth, `--only 'docs/**/*.md'` matches the path (`*` stays within one folder, `**` spans any number), and `--only '*.{jpg,png}'` matches either. It fails if nothing matches. `--verify` still checks the whole archive's checksum.

`list` and `decompress` flag risky contents: programs disguised as documents (`invoice.pdf` that's really a Windows program, `photo.jpg.exe`), names that use invisible characters to fake their extension, files that run code when opened (`.vbs`, `.scr`, ...), setuid bits, links pointing outside the archive, and archives nested inside. This isn't a virus scanner, it catches the tricks used to get someone to open a file they shouldn't. Extracted files also keep the archive's "downloaded from the internet" mark (macOS quarantine, Windows Mark of the Web), so Gatekeeper and SmartScreen still check any program inside before it runs.

### Search, replace and pick columns (grep, sed and awk)

Three commands cover what people use grep, sed and awk for, with plain arguments instead of their mini-languages. They read files, folders (skipping `.git` and whatever `.vaqumignore` lists), stdin (`-`), and the files **inside archives**: `.vqm` (including encrypted ones), zip and tar.gz, read in place and never extracted to disk. A file inside an archive shows as `backup.vqm::backup/src/main.rs`; add `-z` to also look inside archives found while walking a folder.

```sh
# search: grep
vaqum search TODO                          # names and lines containing TODO, here and below
vaqum search -w -C 2 parse src/            # whole word, 2 lines of context around each match
vaqum search -l api_key backup.vqm         # which files inside the archive mention api_key
vaqum search -c -g '*.rs' unwrap           # how many matching lines, per Rust file
vaqum search -E -o 'v\d+\.\d+' CHANGELOG.md  # print just the matching text
vaqum search -v DEBUG app.log              # lines without DEBUG

# replace: sed. Shows a diff first; nothing changes until --write
vaqum replace colour color docs/           # preview
vaqum replace colour color docs/ --write --backup
vaqum replace -E '(\w+)@old\.com' '$1@new.com' users.csv
vaqum replace --delete DEBUG app.conf      # delete lines containing DEBUG
vaqum replace --add-after '[server]' 'port = 8080' app.ini
vaqum replace --lines 1-5 --delete '' notes.md
vaqum replace --script 's/a/b/g; /^#/d' f  # full sed-style scripts work too

# fields: awk
vaqum fields 1,3 access.log                # columns 1 and 3
vaqum fields 2- -F: /etc/passwd            # column 2 to the end, split on ':'
vaqum fields name,amount sales.csv --where 'amount > 100'
vaqum fields 'sum(amount), avg(amount), count() by region' sales.csv
vaqum fields '$3 >= 500 { printf "%-8s %s\n", $1, $2 }' access.log
```

- **search** matches names and lines and highlights matches. Flags: `-i` ignore case, `-E` regex, `-w` whole words, `-x` whole lines, `-v` invert, `-c` counts, `-l`/`-L` files with/without a match, `-o` only the match, `-A`/`-B`/`-C` context, `-m` max per file, `-e` several patterns, `-g`/`--exclude` globs, `--json`, `-q`. Exit codes match grep: 0 found, 1 not found, 2 trouble.
- **replace** previews every change as a colored diff. `--write` applies it: atomically, keeping permissions and following symlinks to the real file, with optional `--backup`. Matches are literal unless `-E` (then `$1` / `${name}` in the replacement). `--first` changes only the first match per line, and `--lines` / `--where` limit which lines change. `--delete`, `--keep`, `--add-before` and `--add-after` work on whole lines. Binary files are skipped; files inside archives can be previewed but not written. `--script` runs sed-style scripts (`s///` with `g`/`i`/`N` flags, `d`, `p`, `q`, `y`, `i`/`a`/`c`, line and `/regex/` addresses, ranges, `!`), and `--stdout` prints the result like sed.
- **fields** splits lines on spaces (or `-F`, which takes a character, `tab`, or a regex). `.csv` files are read as CSV (quoted fields, with the first line as column names) and written back as CSV, and `.tsv` as tabs. Pick columns with `1,3`, `2-4`, `2-` or names. Filter with `--where`. Summarize with `count() sum() avg() min() max() first() last() distinct()`, then `by` and `where`. Or write awk-style rules: `[condition] { print …; printf …; next }` with `$1`, `$NF`, `NR`, `NF`, `FILENAME`, names, arithmetic, comparisons, `~` regex matches and `length tolower toupper substr index int abs trim sprintf`. Values compare as numbers when both look numeric, like awk. `--to` picks plain, CSV, TSV, JSON or an aligned table.

### Large files (GB to TB)

vaqum streams everything, so memory stays flat no matter how big the input is, and sizes are 64-bit throughout. Compression uses about 50 MB per core it runs on (about 500 MB on a 10-core machine; `-t 2` keeps it near 100 MB); decompression uses under 15 MB. On a 10-core laptop that's roughly 1.5 GB/s compressing and 1 GB/s decompressing for typical data.

- **Disk space:** compressing needs room for the archive only; it's written in a single pass. Decompressing needs room for the output only, including `--verify` and dedup archives. (A dedup archive piped in through stdin is the exception: it's staged in a temp file first.)
- **Speed:** zstd (the default) uses every core; `--max` (xz) is single-threaded and slow, so it's best kept for smaller files.
- **Limits:** an encrypted archive can hold up to 256 TiB. `list` and `--only` read through the archive from the start, so they take longer on very large ones. `diff` compares files over 64 MiB by checksum rather than line by line. The browser viewer handles archives up to 1.5 GB.

### Sending archives to people

`vaqum keygen` creates your personal key and prints your public key, a single `vqm1…` string that's safe to share anywhere. Others use it to encrypt archives only you can open, and to check archives you signed:

```sh
vaqum keygen                                         # once; saved to ~/.config/vaqum/identity
vaqum pubkey                                         # print your public key to send to people

vaqum compress plans/ -r --to vqm1…alice --to vqm1…bob -o plans.vqm   # only Alice and Bob can open it
vaqum compress plans/ -r --to vqm1…alice --sign -o plans.vqm          # ...and prove it came from you
vaqum decompress plans.vqm --from vqm1…you                            # Alice: check the sender, then extract
vaqum verify plans.vqm --from vqm1…you                                # or just check the signature
```

`--to` also accepts a file containing the key. Your own identity is used automatically to open archives sent to you (`-i` picks another). Signatures are standard minisign files (`plans.vqm.minisig`), sent alongside the archive. `decompress --from` refuses to extract anything unless the signature matches.

When you compress, vaqum also checks what you're packing for things that look like secrets (`.env` files, SSH keys, `.pem` files, AWS/GitHub/Stripe/OpenAI/Anthropic tokens, and more) and warns you, without printing the secret itself. Leave them out with `--exclude`, encrypt with `-e` or `--to`, or skip the check with `--no-secret-check`.

### App secrets: an encrypted `.env` you can commit

```sh
vaqum secrets init                       # creates .env.vqm, with you as its first member
vaqum secrets import .env                # encrypt an existing .env (then delete the plain one)
vaqum secrets set STRIPE_KEY             # add or change one (asks for the value, or reads stdin)
vaqum secrets add-member vqm1…teammate   # share with a teammate
vaqum run -- npm start                   # start your app with the secrets as environment variables
```

The file keeps names and members readable and values encrypted, so it's safe to commit and pull requests still show *which* secret changed:

```
member: vqm1…alice
DATABASE_URL=vqm:X5kJa-jlHya0…
STRIPE_KEY=vqm:m4wvk94VLnqi…
```

- Only members can read values. Any edit by a non-member (changing, moving, renaming or deleting a secret, or adding themselves as a member) is detected and refused.
- `vaqum run` decrypts in memory and passes the secrets to your app as environment variables; no plain-text `.env` is written. Apps that read `process.env` / `os.environ`, or load `.env` through a dotenv library, work unchanged.
- `remove-member` re-encrypts everything under a new key, and reminds you to rotate the secrets, since a removed member may have kept copies.
- In CI, put a dedicated key (made with `vaqum keygen --no-passphrase`) in the CI's secret store as `VAQUM_IDENTITY`, or a protected key plus `VAQUM_IDENTITY_PASSPHRASE`.

Your key itself is protected by a passphrase (asked once per command, never stored); `vaqum passphrase` adds, changes or removes it, and `vaqum pubkey` never needs it.

### Opening archives without installing anything

Send someone a `.vqm` archive and they can open it at [marcdomain.github.io/vaqum](https://marcdomain.github.io/vaqum/): drop the file in, enter the password if there is one, and download the files. Decryption and extraction happen in their browser, so nothing is uploaded. Archives encrypted for people with `--to` need the command-line tool (see [web/README.md](web/README.md)).

Use `-` for stdin/stdout to pipe data through vaqum. Status messages go to stderr so they never mix with the data:

```sh
cat data.csv | vaqum compress - > data.vqm            # stdin -> stdout
pg_dump mydb | vaqum compress - -o db.sql.vqm          # stdin -> file
vaqum decompress db.sql.vqm -o - | psql mydb           # file -> stdout
vaqum decompress backup.vqm -o - | tar x               # a directory archive streams out as tar
ssh server 'vaqum compress - < big.log' > big.log.vqm
```

`--exclude <pattern>` (repeatable) skips matching paths under a compressed directory — end it with `/` to exclude a directory (and everything under it), omit it to exclude a file; a name with no `/` matches at any depth. Also read automatically from a `.vaqumignore` file (same syntax, one pattern per line) at each directory's root.

`diff` has three stackable output modes:

- *(default)* — unified diff printed to the terminal
- `--html <file>` — self-contained, offline, side-by-side HTML report
- `--open` — same HTML report, written to a temp file and opened in your default browser (skip `--html` to use this alone)
- `-e, --editor` — hands off to `code --diff a b` (VS Code's live, editable split view); override the editor with `$VAQUM_DIFF_EDITOR`. For directories, opens one tab per modified text file. A `.vqm` side is decompressed to a scratch copy first — edits there don't save back into the archive.

`compress -e` (or `--key-file <f>`) encrypts the output with ChaCha20-Poly1305, keyed by an Argon2id-derived password (or the keyfile's bytes) — the key itself is never stored, only the salt. `decompress` auto-detects encryption and prompts for the password (or takes `--key-file`).

`decompress` also refuses archives that claim an implausible expansion ratio (>1000:1 by default) or would exceed available disk space, to guard against decompression bombs; tune with `--max-ratio` or bypass with `--force`.

A progress bar shows automatically on `compress`, `decompress`, `dedupe`, and `shred` whenever output is an interactive terminal; it's auto-suppressed when piped/redirected, or explicitly with `-q`/`--quiet`.

## Development

```sh
cargo build
cargo test                                    # spawns the real binary (tests/cli.rs)
cargo clippy --all-targets -- -D warnings
cargo audit                                   # known-vulnerable dependencies (cargo install cargo-audit)
cd fuzz && cargo +nightly fuzz run archive    # fuzz the archive reader (also: tar_extract, names, secrets_file, text_scripts)
./scripts/container-test.sh                   # Linux containers: tests, static builds on many distros, npm install
cargo fmt --all -- --check
```

CI runs the same checks on Linux, macOS, and Windows for every push/PR.
Tagged releases (`vX.Y.Z`) trigger `.github/workflows/release.yml`, which
cross-builds binaries, publishes a GitHub Release, and pushes to npm and
the Homebrew tap — see `packaging/homebrew/README.md` for tap setup.
On npm, each platform's binary is published as its own package
(`@marcdomain/vaqum-<os>-<arch>`, built by `npm/scripts/build-platform-packages.js`)
and pulled in through the main package's `optionalDependencies`.

Re-record the demo above with `./demo/render.sh` (needs [VHS](https://github.com/charmbracelet/vhs), ffmpeg, and Chrome or Chromium). Each step is a short tape in `demo/scenes/`, with its caption on the `# caption:` line; the script builds vaqum, sets up sample files (`demo/setup.sh`), records every scene, and joins them into `demo.gif`.

## Security

vaqum is built to safely open archives from people you don't trust: it refuses paths that would escape the output folder, stops decompression bombs, and never leaves half-written files. See [SECURITY.md](SECURITY.md) for the encryption details, known limits, and how to report a vulnerability.

## License

MIT
