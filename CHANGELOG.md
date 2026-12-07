# Changelog

Each version ships vaqum's binaries on GitHub Releases (macOS, Linux, Windows and Android, signed with build provenance) and on npm (`@marcdomain/vaqum`).

## 1.4.1 (2026-12-08)

- **Security:** serde_json 1.0.157, fixing a stack overflow when parsing deeply nested JSON from untrusted input ([RUSTSEC-2026-0650](https://rustsec.org/advisories/RUSTSEC-2026-0650)). vaqum parses JSON stored inside archives (the dedup manifest), so a crafted archive could crash it. Also fixes [RUSTSEC-2026-0649](https://rustsec.org/advisories/RUSTSEC-2026-0649), in a part of serde_json vaqum doesn't use. Upgrading is recommended.

## 1.4.0 (2026-12-06)

- **`vaqum replace`** finds and replaces text in files and folders, and shows a diff before anything changes:
  ```sh
  vaqum replace colour color docs/            # preview
  vaqum replace colour color docs/ --write    # apply (atomic, keeps permissions; --backup keeps originals)
  ```
  Also `-E` with `$1` groups, `-w`, `--first`, `--lines 10-20`, `--where`, `--delete`, `--keep`, `--add-before`, `--add-after`, and full sed-style scripts with `--script`.
- **`vaqum fields`** picks columns and totals up text and CSV, without awk's syntax:
  ```sh
  vaqum fields 1,3 access.log
  vaqum fields name,amount sales.csv --where 'amount > 100'
  vaqum fields 'sum(amount), count() by region' sales.csv
  ```
  CSV files are detected, with the first line naming the columns. Awk-style rules with `printf` work too, and `--to` gives CSV, TSV, JSON or a table.
- **`vaqum search`** does what grep does: `-w`, `-x`, `-v`, `-c`, `-l`, `-L`, `-o`, `-A`/`-B`/`-C` context, `-m`, several `-e` patterns, `--include`/`--exclude` globs, `--json`, `-q` and highlighted matches.
- All three read files inside `.vqm`, zip and tar.gz archives without extracting them, read stdin with `-`, and skip `.git` and what `.vaqumignore` lists (`--all` reads everything).
- Change: `search` no longer looks inside `.git`, `.hg` and `.svn` folders unless you add `--all`.
- Dependency updates: zip, zxcvbn and sha2, and pin-project-lite (replacing a yanked version).

## 1.3.3 (2026-11-30)

- **Security:** curve25519-dalek 5.1.0, fixing a scalar multiplication bug in its AVX-512 backend ([RUSTSEC-2026-0620](https://rustsec.org/advisories/RUSTSEC-2026-0620)). It affects archives encrypted for people (`compress --to`) and app secrets on CPUs with AVX-512. Upgrading is recommended.
- Each GitHub Release now carries its changelog section and how to install it.
- Dependency updates: zip, zstd, clap, toml, globset, walkdir and anyhow.

## 1.3.2 (2026-11-21)

- Each password and passphrase prompt says how to supply it when no one is at the keyboard (key file, environment variable or pipe).
- An empty secret value piped in is refused instead of being saved.

## 1.3.1 (2026-11-21)

- **App secrets:** `vaqum secrets` keeps an encrypted `.env` (`.env.vqm`) that's safe to commit. Names and members stay readable while values are encrypted, each member has their own access, and non-members can't read or alter it.
- **`vaqum run -- <cmd>`** passes secrets to a command as environment variables, never on disk.
  ```sh
  vaqum run -- npm start
  ```
- `vaqum keygen` protects the key with a passphrase by default (Argon2id + ChaCha20-Poly1305). `vaqum passphrase` adds, changes or removes it. `pubkey` never needs it.
- For CI: `VAQUM_IDENTITY` and `VAQUM_IDENTITY_PASSPHRASE`.

## 1.3.0 (2026-11-21)

- **Encrypt for people:** `vaqum keygen` and `pubkey`, then `compress --to` (X25519, following age's design).
- **Signatures:** `--sign`, `sign`, `verify` and `decompress --from` (minisign).
- **`vaqum list`** (alias `ls`) shows what's in an archive, with `--json`.
- **`decompress --only`** extracts selected files, with wildcards like `'*.rs'` or `'docs/**/*.md'`.
- `-` reads from stdin or writes to stdout for pipes.
- **Browser viewer:** open `.vqm` archives in the browser, entirely on your device.
- Leak check: `compress` warns about `.env` files, private keys and API tokens.
- `list` and `decompress` flag risky contents, and extracted files keep the "downloaded from the internet" mark (macOS quarantine, Windows MOTW).
- New archives use the `.vqm` extension; `.vaqum` archives still open.
- Static Linux builds that run on any distro, and Windows ARM64.
- Large files: compress writes in one pass (half the disk space), about 30% faster compress and 40% faster verify, and search and diff use constant memory.
- Safer writes: outputs go through temp files moved into place, are fsynced first, and Ctrl-C cleans up. Archive names that escape the output folder are refused, and decompression stops when output exceeds the size the header declares.
- Stronger Argon2id settings for new encrypted archives.
- `dedupe --link` re-checks files byte for byte before linking. `shred` refuses symlinks and warns about SSD and copy-on-write limits.

## 1.2.5 (2026-11-02)

- npm installs the binary as a per-platform package (`@marcdomain/vaqum-<os>-<arch>`) instead of downloading it after install.

## 1.2.4 (2026-10-18)

- A features table in the README.

## 1.2.3 (2026-08-29)

- Progress for long operations.
- Clearer handling of archives vaqum didn't make.

## 1.2.2 (2026-08-27)

- `vaqum info` shows details about an archive.

## 1.2.1 (2026-08-27)

- Compress several files and folders into one archive.

## 1.2.0 (2026-08-25)

- **Encryption:** password-protected archives.

## 1.1.1 (2026-08-24)

- Fixed running on Termux.
- Updated `--help`.

## 1.1.0 (2026-08-24)

- Runs on Android (Termux).

## 1.0.1 (2026-08-24)

- README and package fixes.

## 1.0.0 (2026-08-23)

- Default zstd level 9 instead of 19: 5x faster and 12% smaller output.

## 0.1.1 (2026-08-23)

- Published on npm as `@marcdomain/vaqum`.

## 0.1.0 (2026-08-23)

- First release: compress, decompress, diff, search, find duplicates and shred.
