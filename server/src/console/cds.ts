// Code Designer Script (CDS) compiled by the emulator's own compiler: `<program> cds check|compile - --json
// [--labels <dir>]`, the script on standard input and includes relative to its folder. The emulator holds the
// compiler (Ps2Emulator's and NdsEmulator's crates/cds, one dialect each), so the editor's diagnostics and the AI's
// tools agree.

import { execFile } from 'node:child_process';
import { existsSync } from 'node:fs';

export interface CdsRequest {
  /** The emulator program (ps2.exe, nds.exe), from the script's console's launch configuration. */
  program: string;
  /** `check` gives diagnostics only; `compile` codes, words and sidecars too. */
  mode: 'check' | 'compile';
  source: string;
  /** The script's folder: where its includes are. */
  dir?: string;
  /** A folder of label sets its `:refs` may name. */
  labels?: string;
}

/** The CLI's arguments for a request. */
export function cdsArgs(request: Pick<CdsRequest, 'mode' | 'labels'>): string[] {
  const args = ['cds', request.mode, '-', '--json'];
  if (request.labels) { args.push('--labels', request.labels); }
  return args;
}

/** Compiles; resolves to the CLI's JSON (which reports errors itself, so its exit code is not a failure). */
export function runCds(request: CdsRequest): Promise<unknown> {
  return new Promise((resolve, reject) => {
    const labels = request.labels && existsSync(request.labels) ? request.labels : undefined;
    const cwd = request.dir && existsSync(request.dir) ? request.dir : undefined;
    const child = execFile(request.program, cdsArgs({ mode: request.mode, labels }), {
      cwd, windowsHide: true, timeout: 30_000, maxBuffer: 64 << 20,
    }, (error, stdout, stderr) => {
      const text = stdout.trim();
      if (text.startsWith('{')) {
        try { resolve(JSON.parse(text)); return; } catch { /* fall through */ }
      }
      const detail = stderr.trim() || error?.message || 'no output';
      reject(new Error(/unknown command|usage/i.test(detail)
        ? `This emulator has no CDS compiler (\`cds\` command): ${detail}`
        : `The CDS compiler failed: ${detail}`));
    });
    child.stdin?.end(request.source);
  });
}
