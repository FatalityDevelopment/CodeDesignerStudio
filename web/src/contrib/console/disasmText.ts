// How the Disassembly editor colours a line, as Code Designer does: operands split into registers (by their
// MIPS role), numbers and punctuation; a branch's distance in instructions ("+7▼"); and hint comments with
// their values, addresses and labels picked out. Plain text in, tokens out, so it is testable without a DOM.

import { fromBase64, hex } from './cdp';

/** A run of text and the class that colours it ('' for none). */
export interface Token { text: string; cls: string }

/** MIPS register names by role, coloured like Code Designer's `dbg-reg-*`. */
const ROLE: Record<string, string> = {
  zero: 'zero', at: 'at', v0: 'v', v1: 'v', a0: 'a', a1: 'a', a2: 'a', a3: 'a',
  t0: 't', t1: 't', t2: 't', t3: 't', t4: 't', t5: 't', t6: 't', t7: 't', t8: 't', t9: 't',
  s0: 's', s1: 's', s2: 's', s3: 's', s4: 's', s5: 's', s6: 's', s7: 's', s8: 's',
  k0: 'k', k1: 'k', gp: 'gp', sp: 'sp', fp: 'sp', ra: 'ra',
};

/** The class of a register name: its role for MIPS GPRs, `reg` for other registers ($f0, vf1, ...). */
function registerClass(name: string): string | null {
  const bare = name.replace(/^\$/, '').toLowerCase();
  if (ROLE[bare]) { return `dis-reg-${ROLE[bare]}`; }
  if (/^(f\d+|vf\d+|vi\d+|acc|hi|lo|sa|q|p|i|r)$/.test(bare) || name.startsWith('$')) { return 'dis-reg'; }
  return null;
}

/** Operand text as coloured tokens: registers, numbers, punctuation. */
export function operandTokens(operands: string): Token[] {
  const tokens: Token[] = [];
  const pattern = /(\$?[A-Za-z_][A-Za-z0-9_.]*)|(-?0x[0-9a-fA-F]+|-?\d+)|([,()[\]+])|(\s+)|(.)/g;
  for (const m of operands.matchAll(pattern)) {
    const [text, word, number, punct] = m;
    if (word) { tokens.push({ text, cls: registerClass(word) ?? 'dis-name' }); }
    else if (number) { tokens.push({ text, cls: 'dis-num' }); }
    else if (punct) { tokens.push({ text, cls: 'dis-punct' }); }
    else { tokens.push({ text, cls: '' }); }
  }
  return tokens;
}

/** How far a branch goes, in instructions of this size: "+7▼" (down), "-3▲" (up). */
export function branchDistance(from: number, to: number, size: number): string {
  const count = Math.trunc((to - from) / Math.max(1, size));
  return count >= 0 ? `+${count}▼` : `${count}▲`;
}

/**
 * A hint comment as coloured tokens: quoted strings, 8-digit values (addresses when `isAddress` says so),
 * short offsets, arrows and the [TAKEN] / [NOT TAKEN] markers.
 */
export function commentTokens(text: string, isAddress: (value: number) => boolean): Token[] {
  const tokens: Token[] = [];
  const pattern = /("(?:[^"\\]|\\.)*"?)|(\[(?:NOT )?TAKEN\])|\b(0x[0-9a-fA-F]{8,16})\b|\b(0x[0-9a-fA-F]{1,7})\b|([←→])|([^"[0←→x]+|.)/g;
  for (const m of text.matchAll(pattern)) {
    const [all, quoted, taken, wide, short, arrow] = m;
    if (quoted) { tokens.push({ text: all, cls: 'dis-c-string' }); }
    else if (taken) { tokens.push({ text: all, cls: taken.startsWith('[NOT') ? 'dis-c-not-taken' : 'dis-c-taken' }); }
    else if (wide) { tokens.push({ text: all, cls: isAddress(Number.parseInt(wide.slice(-8), 16)) ? 'dis-c-address' : 'dis-c-value' }); }
    else if (short) { tokens.push({ text: all, cls: 'dis-c-offset' }); }
    else if (arrow) { tokens.push({ text: all, cls: 'dis-c-arrow' }); }
    else if (tokens.length && tokens[tokens.length - 1].cls === '') { tokens[tokens.length - 1].text += all; }
    else { tokens.push({ text: all, cls: '' }); }
  }
  return tokens;
}

/** A register value as Code Designer shows it: upper-case hex in 32-bit groups joined by '_'. */
export function groupedHex(hex: string): string {
  const upper = hex.toUpperCase();
  if (upper.length <= 8) { return upper; }
  const groups: string[] = [];
  for (let end = upper.length; end > 0; end -= 8) { groups.unshift(upper.slice(Math.max(0, end - 8), end)); }
  return groups.join('_');
}

/** The span a selected branch covers, for marking its target and the rows it jumps over as Code Designer
 *  does. Only conditional and PC-relative branches (`bne`, `bal`…) count; `j` and `jal` mark nothing. */
export function selectedBranch(line: { address: number; flow: string; mnemonic: string; target?: number | null } | undefined):
  { target: number; low: number; high: number } | null {
  if (!line || line.target === null || line.target === undefined) { return null; }
  const branch = line.flow === 'INSTRUCTION_FLOW_BRANCH'
    || (line.flow === 'INSTRUCTION_FLOW_CALL' && line.mnemonic.toLowerCase().startsWith('b'));
  if (!branch) { return null; }
  return { target: line.target, low: Math.min(line.address, line.target), high: Math.max(line.address, line.target) };
}

/** Instruction sets whose instructions are a run of bytes of any length (x86, the 8-bit CPUs), not 16- or 32-bit words. */
const VARIABLE_LENGTH_ISA = /^(x86|i[3-6]86|6502|65c02|65816|z80|sm83|lr35902|spc700)/i;

/**
 * An instruction's bytes as Code Designer shows them: one word in the CPU's byte order when 2 or 4 bytes of a
 * fixed-width instruction set, else the bytes in memory order.
 */
export function wordText(base64: string, bigEndian: boolean, isa = ''): string {
  const bytes = [...fromBase64(base64)];
  if ((bytes.length !== 2 && bytes.length !== 4) || VARIABLE_LENGTH_ISA.test(isa)) {
    return bytes.map(b => hex(b, 2)).join(' ').toUpperCase();
  }
  const ordered = bigEndian ? bytes : bytes.reverse();
  return ordered.map(b => hex(b, 2)).join('').toUpperCase();
}
