// Release notes for one version: its CHANGELOG.md section plus how to install or upgrade.
// Usage: node .github/release-notes.mjs 1.3.3 > notes.md   (used by the release workflow)
import { readFileSync } from 'node:fs';

const version = (process.argv[2] ?? '').replace(/^v/, '');
if (!/^\d+\.\d+\.\d+$/.test(version)) {
  console.error('usage: node .github/release-notes.mjs <version>');
  process.exit(1);
}
const changelog = readFileSync(new URL('../CHANGELOG.md', import.meta.url), 'utf-8');
const start = changelog.search(new RegExp(`^## ${version.replace(/\./g, '\\.')}\\b.*$`, 'm'));
if (start < 0) {
  console.error(`CHANGELOG.md has no "## ${version}" section`);
  process.exit(1);
}
const rest = changelog.slice(start).split('\n').slice(1).join('\n');
const end = rest.search(/^## /m);
const section = (end < 0 ? rest : rest.slice(0, end)).trim();

console.log(`${section}

## Install or upgrade

**npm** (macOS, Linux, Windows)
\`\`\`sh
npm install -g @marcdomain/vaqum@${version}
\`\`\`

**macOS / Linux**, no dependencies
\`\`\`sh
curl -fsSL https://raw.githubusercontent.com/marcdomain/vaqum/main/install.sh | VAQUM_VERSION=${version} sh
\`\`\`

**Windows** (PowerShell), no dependencies
\`\`\`powershell
$env:VAQUM_VERSION = "${version}"; irm https://raw.githubusercontent.com/marcdomain/vaqum/main/install.ps1 | iex
\`\`\`

Or download a binary below. Check that it was built by this repo's release workflow with \`gh attestation verify <file> --repo marcdomain/vaqum\`.

Then run \`vaqum --help\`. [README](https://github.com/marcdomain/vaqum#readme) · [full changelog](https://github.com/marcdomain/vaqum/blob/main/CHANGELOG.md)`);
