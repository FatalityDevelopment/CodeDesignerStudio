// Code Designer Script (CDS), the PS2 patch language, as an editor language: its grammar for highlighting, the
// words completion offers, and what the emulator's compiler (`ps2 cds … --json`, or the DS's `nds cds`, see
// cdsDialects.ts) reports turned into editor markers, output text and the steps of applying a script to the running
// game.

import type * as Monaco from 'monaco-editor';

export const CDS_LANGUAGE = 'cds';

/** Directives: lines the compiler reads itself. */
export const DIRECTIVES = [
  'address', 'hexcode', 'string', 'setreg', 'li', 'la', 'load', 'store', 'mem', 'pointer', 'scope',
  'freeze', 'cond', 'endcond', 'timer', 'endtimer', 'assert', 'breakpoint', 'watchpoint', 'log', 'print',
];

/** The preprocessor's words. */
export const PREPROCESSOR = [
  'const', 'alias', 'macro', 'endmacro', 'include', 'if', 'else', 'endif', 'while', 'endwhile', 'repeat',
  'endrepeat', 'function', 'extern', 'at',
];

/** Instructions (R5900, with the pseudo-instructions CDS takes). */
export const MNEMONICS = [
  'add', 'addi', 'addiu', 'addu', 'and', 'andi', 'beq', 'beql', 'bgez', 'bgezal', 'bgezall', 'bgezl', 'bgtz',
  'bgtzl', 'blez', 'blezl', 'bltz', 'bltzal', 'bltzall', 'bltzl', 'bne', 'bnel', 'break', 'dadd', 'daddi',
  'daddiu', 'daddu', 'div', 'divu', 'dsll', 'dsll32', 'dsllv', 'dsra', 'dsra32', 'dsrav', 'dsrl', 'dsrl32',
  'dsrlv', 'dsub', 'dsubu', 'j', 'jal', 'jalr', 'jr', 'lb', 'lbu', 'ld', 'ldl', 'ldr', 'lh', 'lhu', 'lq', 'lui',
  'lw', 'lwl', 'lwr', 'lwu', 'lwc1', 'mfhi', 'mflo', 'mthi', 'mtlo', 'movn', 'movz', 'mult', 'multu', 'nor',
  'or', 'ori', 'sb', 'sd', 'sdl', 'sdr', 'sh', 'sll', 'sllv', 'slt', 'slti', 'sltiu', 'sltu', 'sq', 'sra',
  'srav', 'srl', 'srlv', 'sub', 'subu', 'sw', 'swl', 'swr', 'swc1', 'sync', 'syscall', 'xor', 'xori',
  'mfc0', 'mtc0', 'mfc1', 'mtc1', 'add.s', 'sub.s', 'mul.s', 'div.s', 'mov.s', 'neg.s', 'abs.s', 'sqrt.s',
  'cvt.s.w', 'cvt.w.s', 'c.eq.s', 'c.lt.s', 'c.le.s', 'bc1t', 'bc1f', 'bc1tl', 'bc1fl', 'mult1', 'div1',
  'mflo1', 'mfhi1', 'pand', 'por', 'pxor', 'pnor', 'paddw', 'psubw', 'pcpyld', 'pcpyud', 'pextlw',
  'nop', 'move', 'b', 'beqz', 'bnez', 'not', 'neg', 'negu', 'blt', 'bgt', 'ble', 'bge', 'bltu', 'bgtu',
  'bleu', 'bgeu',
];

export const REGISTERS = [
  'zero', 'at', 'v0', 'v1', 'a0', 'a1', 'a2', 'a3', 't0', 't1', 't2', 't3', 't4', 't5', 't6', 't7', 's0', 's1',
  's2', 's3', 's4', 's5', 's6', 's7', 't8', 't9', 'k0', 'k1', 'gp', 'sp', 'fp', 'ra',
];

/** Highlighting, as Code Designer colours CDS. */
export const MONARCH: Monaco.languages.IMonarchLanguage = {
  ignoreCase: true,
  directives: DIRECTIVES,
  preprocessor: PREPROCESSOR,
  mnemonics: MNEMONICS,
  registers: REGISTERS,
  tokenizer: {
    root: [
      [/\/\*/, 'comment', '@comment'],
      [/(\/\/|;|#).*$/, 'comment'],
      [/"([^"\\]|\\.)*"/, 'string'],
      [/^\s*:?[a-zA-Z_]\w*:/, 'type.identifier'],
      [/:[a-zA-Z_][\w.]*/, 'type.identifier'],
      [/\b(hi|lo)(?=\()/, 'keyword'],
      [/\$(zero|at|v[01]|a[0-3]|t[0-9]|s[0-7]|k[01]|gp|sp|fp|ra|f\d+|\d+)\b/, 'variable'],
      [/\$[0-9a-fA-F]+\b/, 'number.hex'],
      [/0x[0-9a-fA-F]+\b/, 'number.hex'],
      [/\b[0-9a-fA-F]{8}\s+[0-9a-fA-F]{8}\b/, 'number.hex'],
      [/-?\d+\b/, 'number'],
      [/mem(\.[bhwd])?(?=\[)/, 'keyword'],
      [/[a-zA-Z_][\w.]*/, {
        cases: {
          '@directives': 'keyword',
          '@preprocessor': 'keyword.control',
          '@mnemonics': 'predefined',
          '@registers': 'variable',
          '@default': 'identifier',
        },
      }],
      [/[{}()[\]]/, '@brackets'],
    ],
    comment: [
      [/\*\//, 'comment', '@pop'],
      [/./, 'comment'],
    ],
  },
};

export const LANGUAGE_CONFIGURATION: Monaco.languages.LanguageConfiguration = {
  comments: { lineComment: '//', blockComment: ['/*', '*/'] },
  brackets: [['{', '}'], ['[', ']'], ['(', ')']],
  autoClosingPairs: [{ open: '"', close: '"' }, { open: '(', close: ')' }, { open: '[', close: ']' }],
};

/** What `ps2 cds … --json` (or `nds cds`) reports. Codes and values are 8-digit hex. */
export interface CdsDiagnostic {
  severity: 'error' | 'warning';
  code: string | null;
  line: number;
  column: number;
  message: string;
}

/** An assert's comparison: memory against the value, unsigned. */
export type AssertOp = '==' | '!=' | '<' | '>';

export type CdsSidecar =
  /** `op` is the DS compiler's; the PS2's says `equal` only. */
  | { kind: 'assert'; address: string; equal: boolean; op?: AssertOp; value: string; line: number }
  | { kind: 'breakpoint'; address: string; line: number }
  | { kind: 'watchpoint'; address: string; size: number; access: 'read' | 'write' | 'readwrite'; line: number }
  | { kind: 'log'; message: string; line: number };

export interface CdsResult {
  errors: boolean;
  /** The CPU the script is for (the DS's `cpu arm9|arm7`); the PS2's compiler does not say (the EE). */
  cpu?: string;
  diagnostics: CdsDiagnostic[];
  codes?: Array<{ code: string; value: string; line: number }>;
  /** `size` (1, 2 or 4 bytes) from the DS's compiler; the PS2's are words. */
  words?: Array<{ address: string; word: string; size?: number }>;
  sidecars?: CdsSidecar[];
}

/** A marker's place and text (severity left as a word, so this has no Monaco to import). */
export interface CdsMarker {
  startLineNumber: number;
  startColumn: number;
  endLineNumber: number;
  endColumn: number;
  message: string;
  severity: 'error' | 'warning';
  code?: string;
}

/** Markers for diagnostics: from the column to the end of the token there (the whole line from column 1). */
export function markersFor(diagnostics: ReadonlyArray<CdsDiagnostic>, lineText: (line: number) => string): CdsMarker[] {
  return diagnostics.map(d => {
    const text = lineText(d.line);
    let start = Math.max(1, d.column);
    let end = text.length + 1;
    if (d.column > 1) {
      const rest = text.slice(start - 1);
      const token = /^[^\s,()[\]]+/.exec(rest);
      end = start + (token ? token[0].length : 1);
    } else {
      start = text.length - text.trimStart().length + 1;
    }
    return {
      startLineNumber: d.line, startColumn: start, endLineNumber: d.line, endColumn: Math.max(end, start + 1),
      message: d.message, severity: d.severity, code: d.code ?? undefined,
    };
  });
}

/** Labels a script defines (`name:`), for completion of `:refs`. */
export function labelsIn(source: string): string[] {
  const names = new Set<string>();
  for (const m of source.matchAll(/^\s*:?([a-zA-Z_]\w*):\s*(?:\/\/.*|;.*)?$/gm)) { names.add(m[1]); }
  return [...names];
}

/** The compile as output text: diagnostics, sidecars, then the codes. */
export function resultText(name: string, r: CdsResult): string {
  const lines: string[] = [];
  const errors = r.diagnostics.filter(d => d.severity === 'error').length;
  lines.push(`${name}: ${r.codes?.length ?? 0} codes, ${r.words?.length ?? 0} words; ${errors} errors, ${r.diagnostics.length - errors} warnings`);
  for (const d of r.diagnostics) {
    lines.push(`  ${d.line}:${d.column} ${d.severity}${d.code ? ` ${d.code}` : ''}: ${d.message}`);
  }
  for (const s of r.sidecars ?? []) { lines.push(`  line ${s.line}: ${sidecarText(s)}`); }
  for (const c of r.codes ?? []) { lines.push(`${c.code} ${c.value}`); }
  return lines.join('\n');
}

function sidecarText(s: CdsSidecar): string {
  switch (s.kind) {
    case 'assert': return `assert mem[${s.address}] ${assertOp(s)} ${s.value}`;
    case 'breakpoint': return `breakpoint ${s.address}`;
    case 'watchpoint': return `watchpoint ${s.access} ${s.address}, ${s.size} bytes`;
    case 'log': return `log "${s.message}"`;
  }
}

/** Applying a script: asserts to check first, then the codes as one cheat (applied every frame, as Code
 *  Designer's cheat engine would), then breakpoints and watchpoints, and messages to show. */
export interface ApplyPlan {
  asserts: Array<{ address: number; op: AssertOp; value: number; line: number }>;
  cheat: string;
  breakpoints: Array<{ address: number; line: number }>;
  watchpoints: Array<{ address: number; size: number; kind: 'READ' | 'WRITE' | 'ACCESS'; line: number }>;
  logs: string[];
}

export function applyPlan(r: CdsResult): ApplyPlan {
  const plan: ApplyPlan = {
    asserts: [], cheat: (r.codes ?? []).map(c => `${c.code} ${c.value}`).join('\n'), breakpoints: [], watchpoints: [], logs: [],
  };
  const n = (hex: string) => parseInt(hex, 16) >>> 0;
  for (const s of r.sidecars ?? []) {
    switch (s.kind) {
      case 'assert': plan.asserts.push({ address: n(s.address), op: assertOp(s), value: n(s.value), line: s.line }); break;
      case 'breakpoint': plan.breakpoints.push({ address: n(s.address), line: s.line }); break;
      case 'watchpoint': plan.watchpoints.push({
        address: n(s.address), size: s.size, line: s.line,
        kind: s.access === 'read' ? 'READ' : s.access === 'write' ? 'WRITE' : 'ACCESS',
      }); break;
      case 'log': plan.logs.push(s.message); break;
    }
  }
  return plan;
}

function assertOp(s: { equal: boolean; op?: AssertOp }): AssertOp {
  return s.op ?? (s.equal ? '==' : '!=');
}

/** Whether memory holding `found` passes an assert (unsigned, as the compilers compare). */
export function assertHolds(op: AssertOp, found: number, value: number): boolean {
  const [a, b] = [found >>> 0, value >>> 0];
  switch (op) {
    case '==': return a === b;
    case '!=': return a !== b;
    case '<': return a < b;
    case '>': return a > b;
  }
}
