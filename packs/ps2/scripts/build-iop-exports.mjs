// Builds knowledge/iop-exports.json, the names of IOP library exports by library and index, from PCSX2's
// machine-generated pcsx2/IopModuleNames.cpp plus knowledge/iop-exports.overlay.json (libraries ps2sdk declares and
// PCSX2 does not list). The PS2 pack names IOP module code from it.
//
//   node packs/ps2/scripts/build-iop-exports.mjs <pcsx2 checkout>

import { execFileSync } from 'node:child_process';
import { readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

const pcsx2 = process.argv[2];
if (!pcsx2) {
  console.error('usage: node build-iop-exports.mjs <pcsx2 checkout>');
  process.exit(1);
}
const knowledge = fileURLToPath(new URL('../knowledge/', import.meta.url));
const source = readFileSync(join(pcsx2, 'pcsx2', 'IopModuleNames.cpp'), 'utf8');
let commit = 'unknown';
try { commit = execFileSync('git', ['-C', pcsx2, 'log', '-1', '--format=%h'], { encoding: 'utf8' }).trim(); } catch { /* not a git checkout */ }

/** @type {Record<string, Record<string, string>>} */
const modules = {};
let current = null;
let skipping = false;
for (const line of source.split(/\r?\n/)) {
  // PCSX2 keeps an old list of undocumented names under #if 0; it does not use them, and neither do we.
  if (/^\s*#if\s+0\b/.test(line)) { skipping = true; continue; }
  if (skipping) { if (/^\s*#endif\b/.test(line)) { skipping = false; } continue; }
  let m = /^\s*MODULE\(\s*(\w+)\s*\)/.exec(line);
  if (m) { current = m[1]; modules[current] ??= {}; continue; }
  if (/^\s*END_MODULE\b/.test(line)) { current = null; continue; }
  m = /^\s*EXPORT\(\s*(\d+)\s*,\s*(\w+)\s*\)/.exec(line);
  if (m && current) { modules[current][String(Number(m[1]))] = m[2]; }
}

const overlay = JSON.parse(readFileSync(join(knowledge, 'iop-exports.overlay.json'), 'utf8'));
for (const [name, exports] of Object.entries(overlay.modules)) { Object.assign(modules[name] ??= {}, exports); }

const sorted = Object.fromEntries(Object.keys(modules).sort().map(name => [
  name, Object.fromEntries(Object.entries(modules[name]).sort((a, b) => Number(a[0]) - Number(b[0]))),
]));
const out = {
  format: 1,
  source: `PCSX2 ${commit} (pcsx2/IopModuleNames.cpp, GPL-3.0+) and iop-exports.overlay.json (ps2sdk)`,
  // Indices every library has: 0 starts it, 2 shuts it down (1 and 3 are reserved).
  common: { 0: 'start', 2: 'shutdown' },
  modules: sorted,
};
writeFileSync(join(knowledge, 'iop-exports.json'), JSON.stringify(out, null, 1) + '\n');
const count = Object.values(sorted).reduce((n, e) => n + Object.keys(e).length, 0);
console.log(`${Object.keys(sorted).length} libraries, ${count} exports`);
