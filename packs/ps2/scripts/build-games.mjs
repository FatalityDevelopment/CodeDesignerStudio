// Builds knowledge/games.json, every PS2 game's serial, title and region, from PCSX2's GameIndex.yaml (its credits:
// sonyindex.com, serialstation.com, psxdatacenter.com, redump.org). Titles are the English one where the index has
// both. The PS2 pack names the running game, the compatibility list and cheat files from it.
//
//   node packs/ps2/scripts/build-games.mjs <pcsx2 checkout>

import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const pcsx2 = process.argv[2];
if (!pcsx2) {
  console.error('usage: node build-games.mjs <pcsx2 checkout>');
  process.exit(1);
}
const index = readFileSync(join(pcsx2, 'bin', 'resources', 'GameIndex.yaml'), 'utf8');
let commit = 'unknown';
try { commit = execFileSync('git', ['-C', pcsx2, 'log', '-1', '--format=%h'], { encoding: 'utf8' }).trim(); } catch { /* not a git checkout */ }

/** A YAML scalar: quoted ("…" with \" escapes, or '…') or plain, without a trailing # comment. */
function scalar(text) {
  const t = text.trim();
  const double = /^"((?:[^"\\]|\\.)*)"/.exec(t);
  if (double) { return JSON.parse(`"${double[1].replace(/\\'/g, "'")}"`); }
  const single = /^'((?:[^']|'')*)'/.exec(t);
  if (single) { return single[1].replace(/''/g, "'"); }
  return t.replace(/\s+#.*$/, '');
}

const games = [];
let current = null;
for (const line of index.split(/\r?\n/)) {
  const key = /^([A-Z]{4}-\d{5}):\s*$/.exec(line);
  if (key) {
    current = { serial: key[1], name: '', en: '', region: '' };
    games.push(current);
    continue;
  }
  if (!current || !line.startsWith('  ') || line.startsWith('   ')) { continue; }
  const field = /^ {2}(name|name-en|region):\s*(.+)$/.exec(line);
  if (!field) { continue; }
  const value = scalar(field[2]);
  if (field[1] === 'name') { current.name = value; }
  else if (field[1] === 'name-en') { current.en = value; }
  else { current.region = value; }
}
const rows = games.filter(g => g.name || g.en).map(g => [g.serial, g.en || g.name, g.region]);
rows.sort((a, b) => a[0].localeCompare(b[0]));
const out = fileURLToPath(new URL('../knowledge/games.json', import.meta.url));
writeFileSync(out, `${JSON.stringify({ source: `PCSX2 GameIndex.yaml (${commit})`, fields: ['serial', 'title', 'region'], games: rows })}\n`);
console.log(`${rows.length} games → ${out}`);
