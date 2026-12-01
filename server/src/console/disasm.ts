// Disassembly of a memory dump without an emulator running: `<program> disasm <file> --offset --length --at --json`
// (Ps2Emulator's own disassembler, the one its debug server uses), so a dump reads the same as live memory.

import { execFile } from 'node:child_process';

export interface DisasmRequest {
  /** The emulator program (ps2.exe). */
  program: string;
  path: string;
  offset: number;
  length: number;
  /** The address of the first byte. */
  at: number;
}

export interface DisasmLine { address: number; word: number; text: string }

const hexArg = (n: number) => `0x${n.toString(16)}`;

export function disasmArgs(r: Omit<DisasmRequest, 'program'>): string[] {
  return ['disasm', r.path, '--offset', hexArg(r.offset), '--length', hexArg(r.length), '--at', hexArg(r.at >>> 0), '--json'];
}

export function runDisasm(request: DisasmRequest): Promise<DisasmLine[]> {
  for (const n of [request.offset, request.length, request.at]) {
    if (!Number.isSafeInteger(n) || n < 0 || n > 0xffff_ffff) { return Promise.reject(new Error('offset, length and at are 32-bit numbers')); }
  }
  return new Promise((resolve, reject) => {
    execFile(request.program, disasmArgs(request), { windowsHide: true, timeout: 30_000, maxBuffer: 64 << 20 }, (error, stdout, stderr) => {
      const text = stdout.trim();
      if (text.startsWith('[')) {
        try { resolve(JSON.parse(text) as DisasmLine[]); return; } catch { /* fall through */ }
      }
      const detail = stderr.trim() || error?.message || 'no output';
      reject(new Error(/unknown command|usage/i.test(detail)
        ? `This emulator cannot disassemble files (no \`disasm\` command; update it): ${detail}`
        : `Disassembling failed: ${detail}`));
    });
  });
}
