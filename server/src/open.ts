// The launcher Windows runs for a double-clicked console workspace (see shell/associations.ts):
//
//   node src/open.ts [--port 5181] <file>
//
// It starts the Studio server if it is not running, then hands the file to the open workbench tab, or opens the
// workbench in the default browser with the file when no tab is open.

import { execFile, spawn } from 'node:child_process';
import { isAbsolute, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const args = process.argv.slice(2);
const portAt = args.indexOf('--port');
const port = portAt >= 0 ? Number(args.splice(portAt, 2)[1]) : 5181;
const file = args[0] ? (isAbsolute(args[0]) ? args[0] : resolve(args[0])) : undefined;
const base = `http://127.0.0.1:${port}`;

async function healthy(): Promise<boolean> {
  try { return (await fetch(`${base}/api/health`, { signal: AbortSignal.timeout(1500) })).ok; } catch { return false; }
}

async function startServer(): Promise<void> {
  const main = fileURLToPath(new URL('./main.ts', import.meta.url));
  spawn(process.execPath, [main, '--port', String(port)], { detached: true, stdio: 'ignore', windowsHide: true }).unref();
  for (let i = 0; i < 40; i++) {
    await new Promise(r => setTimeout(r, 250));
    if (await healthy()) { return; }
  }
  throw new Error(`The Studio server did not start on port ${port}.`);
}

function openInBrowser(url: string): void {
  // Through the shell's URL handler: the default browser, with no command line to quote.
  if (process.platform === 'win32') { execFile('rundll32.exe', ['url.dll,FileProtocolHandler', url], { windowsHide: true }); }
  else { execFile(process.platform === 'darwin' ? 'open' : 'xdg-open', [url]); }
}

async function deliver(path: string): Promise<boolean> {
  const res = await fetch(`${base}/api/open`, { method: 'POST', body: JSON.stringify({ path }) });
  return !!((await res.json()) as { delivered?: boolean }).delivered;
}

async function main(): Promise<void> {
  const started = !(await healthy());
  if (started) { await startServer(); }
  if (!file) { openInBrowser(`${base}/`); return; }
  // A workbench tab left open reconnects within a few seconds of the server starting: give it the file then.
  for (let waited = 0; ; waited += 500) {
    if (await deliver(file)) { return; }
    if (!started || waited >= 5000) { break; }
    await new Promise(r => setTimeout(r, 500));
  }
  openInBrowser(`${base}/?${new URLSearchParams({ open: file })}`);
}

main().catch(err => {
  console.error(err instanceof Error ? err.message : err);
  process.exitCode = 1;
});
