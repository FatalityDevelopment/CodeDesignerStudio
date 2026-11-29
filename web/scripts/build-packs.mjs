// Builds each console pack's script: packs/<id>/src/main.ts, bundled into packs/<id>/main.js (an ES module the
// workbench imports when the pack activates). React comes from the workbench through the pack API, never bundled.
//
//   node scripts/build-packs.mjs [--check]   --check fails when a built main.js is out of date

import { build } from 'esbuild';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const packs = resolve(fileURLToPath(new URL('../../packs', import.meta.url)));
const check = process.argv.includes('--check');
let stale = 0;
const lf = text => text.replace(/\r\n/g, '\n');

for (const id of readdirSync(packs)) {
  const entry = join(packs, id, 'src', 'main.ts');
  if (!existsSync(entry)) { continue; }
  const out = join(packs, id, 'main.js');
  const result = await build({
    entryPoints: [entry], bundle: true, format: 'esm', target: 'es2022', platform: 'browser', write: false,
    legalComments: 'none', charset: 'utf8',
    banner: { js: `// Built from src/ by \`npm run build:packs\` in web/. Do not edit.` },
    logLevel: 'warning',
  });
  const code = result.outputFiles[0].text;
  if (check) {
    // Line endings aside (git may check files out with CRLF).
    if (!existsSync(out) || lf(readFileSync(out, 'utf8')) !== lf(code)) { console.error(`${id}: main.js is out of date (npm run build:packs).`); stale++; }
    continue;
  }
  const { writeFileSync } = await import('node:fs');
  writeFileSync(out, code);
  console.log(`${id}: main.js (${(code.length / 1024).toFixed(1)} KB)`);
}
if (stale) { process.exit(1); }
