// CDS comes in one dialect per console whose emulator compiles it: the PS2's (R5900, Ps2Emulator's `ps2 cds`) and
// the DS's (ARM and Thumb, NdsEmulator's `nds cds`, from Code Designer NDS). Each has its own editor language, the
// emulator console it runs on, and how its result is applied. This file picks a script's dialect and holds the DS
// grammar; the PS2's is in cdsLanguage.ts.

import type * as Monaco from 'monaco-editor';
import { CDS_LANGUAGE, DIRECTIVES, MNEMONICS, PREPROCESSOR, REGISTERS } from './cdsLanguage';

export const CDS_NDS_LANGUAGE = 'cds-nds';

export interface CdsDialect {
  /** The console id, as emulators describe it, whose launch configurations compile it. */
  console: string;
  /** The editor language. */
  language: string;
  /** The cheat engine format its codes are in. */
  format: string;
  /** The CPU it is applied to when the result names none. */
  cpu: string;
  /** Words completion offers. */
  directives: string[];
  preprocessor: string[];
  mnemonics: string[];
  registers: string[];
  /** Registers complete after `$` (the PS2's `$a0`); the DS's `$` starts a hex number. */
  dollarRegisters: boolean;
  /** The label sets' spaces whose names `:refs` may use (as the compiler's `--labels` reads them). */
  labelSpaces: string[];
}

// ── The DS dialect ──────────────────────────────────────────────────────────────────────────────────────────────────

export const NDS_DIRECTIVES = [
  'address', 'arm', 'thumb', 'cpu', 'hexcode', 'halfcode', 'bytecode', 'string', 'align', 'pool', 'setreg', 'li',
  'la', 'load.w', 'load.h', 'load.b', 'load.sh', 'load.sb', 'store.w', 'store.h', 'store.b', 'mem', 'pointer',
  'scope', 'freeze', 'cond', 'endcond', 'timer', 'endtimer', 'assert', 'breakpoint', 'watchpoint', 'log', 'print',
];

export const NDS_PREPROCESSOR = [
  'const', 'alias', 'macro', 'endmacro', 'include', 'if', 'else', 'endif', 'while', 'endwhile', 'repeat',
  'endrepeat', 'function', 'extern', 'at', 'return',
];

/** ARM and Thumb instructions (without condition and size suffixes), with the aliases the assembler takes. */
export const NDS_MNEMONICS = [
  'adc', 'adcs', 'add', 'adds', 'adr', 'and', 'ands', 'asr', 'asrs', 'b', 'bic', 'bics', 'bkpt', 'bl', 'blx', 'bx',
  'cdp', 'clz', 'cmn', 'cmp', 'eor', 'eors', 'ldc', 'ldm', 'ldmia', 'ldmfd', 'ldr', 'ldrb', 'ldrd', 'ldrh', 'ldrsb',
  'ldrsh', 'lsl', 'lsls', 'lsr', 'lsrs', 'mcr', 'mla', 'mov', 'movs', 'mrc', 'mrs', 'msr', 'mul', 'muls', 'mvn',
  'mvns', 'neg', 'negs', 'nop', 'orr', 'orrs', 'pld', 'pop', 'push', 'qadd', 'qdadd', 'qdsub', 'qsub', 'ror', 'rors',
  'rrx', 'rsb', 'rsbs', 'rsc', 'sbc', 'sbcs', 'smlabb', 'smlal', 'smlawb', 'smulbb', 'smull', 'smulwb', 'stc',
  'stm', 'stmia', 'stmfd', 'str', 'strb', 'strd', 'strh', 'sub', 'subs', 'swi', 'swp', 'swpb', 'teq', 'tst',
  'umlal', 'umull',
];

export const NDS_REGISTERS = [
  'r0', 'r1', 'r2', 'r3', 'r4', 'r5', 'r6', 'r7', 'r8', 'r9', 'r10', 'r11', 'r12', 'sp', 'lr', 'pc', 'cpsr', 'spsr',
];

const CONDITION = '(?:eq|ne|cs|hs|cc|lo|mi|pl|vs|vc|hi|ls|ge|lt|gt|le|al)';
const SUFFIX = '(?:s|b|h|sb|sh|d|t|bt|ia|ib|da|db|fd|ed|fa|ea)';
const BASE = '(?:adc|add|and|bic|eor|orr|rsb|rsc|sbc|sub|mov|mvn|mul|mla|cmp|cmn|tst|teq|lsl|lsr|asr|ror|rrx|neg'
  + '|umull|umlal|smull|smlal|clz|qadd|qsub|qdadd|qdsub|smla(?:bb|bt|tb|tt|wb|wt)|smlal(?:bb|bt|tb|tt)'
  + '|smul(?:bb|bt|tb|tt|wb|wt)|ldr|str|ldm|stm|ldc|stc|swp|push|pop|mrs|msr|mcr|mrc|cdp|swi|svc|bkpt|pld|adr|nop'
  + '|b|bl|blx|bx)';
/** An ARM or Thumb mnemonic with its condition and suffixes in either order (`addeqs`, `addseq`, `ldrneb`). */
export const NDS_MNEMONIC = new RegExp(`^${BASE}${CONDITION}?${SUFFIX}?${CONDITION}?$`, 'i');

/** Highlighting for the DS dialect: `//`, `;` and `@` comments (not `#`, which marks an ARM immediate). */
export const NDS_MONARCH: Monaco.languages.IMonarchLanguage = {
  ignoreCase: true,
  directives: NDS_DIRECTIVES,
  preprocessor: NDS_PREPROCESSOR,
  tokenizer: {
    root: [
      [/\/\*/, 'comment', '@comment'],
      [/(\/\/|;|@).*$/, 'comment'],
      [/"([^"\\]|\\.)*"/, 'string'],
      [/^\s*[0-9a-fA-F]{8}[\s:]+[0-9a-fA-F]{8}\s*$/, 'number.hex'],
      [/^\s*:?[a-zA-Z_][\w.]*:/, 'type.identifier'],
      [/:[a-zA-Z_][\w.]*/, 'type.identifier'],
      [/#?-?(\$|0x)[0-9a-fA-F]+\b/, 'number.hex'],
      [/#?-?\d+\b/, 'number'],
      [/mem(\.[bhw])?(?=\[)/, 'keyword'],
      [/[a-zA-Z_][\w.]*/, {
        cases: {
          '@directives': 'keyword',
          '@preprocessor': 'keyword.control',
          '~(?:r(?:1[0-5]|[0-9])|sp|lr|pc|ip|fp|sl|[cs]psr(?:_[cxsf]+)?)': 'variable',
          [`~${BASE}${CONDITION}?${SUFFIX}?${CONDITION}?`]: 'predefined',
          '@default': 'identifier',
        },
      }],
      [/[{}()[\]!^]/, '@brackets'],
    ],
    comment: [
      [/\*\//, 'comment', '@pop'],
      [/./, 'comment'],
    ],
  },
};

export const NDS_LANGUAGE_CONFIGURATION: Monaco.languages.LanguageConfiguration = {
  comments: { lineComment: '//', blockComment: ['/*', '*/'] },
  brackets: [['{', '}'], ['[', ']'], ['(', ')']],
  autoClosingPairs: [{ open: '"', close: '"' }, { open: '(', close: ')' }, { open: '[', close: ']' }, { open: '{', close: '}' }],
};

// ── Picking the dialect ─────────────────────────────────────────────────────────────────────────────────────────────

export const CDS_DIALECTS: Record<string, CdsDialect> = {
  ps2: {
    console: 'ps2', language: CDS_LANGUAGE, format: 'ps2-raw', cpu: 'ee',
    directives: DIRECTIVES, preprocessor: PREPROCESSOR, mnemonics: MNEMONICS, registers: REGISTERS, dollarRegisters: true,
    labelSpaces: ['ee'],
  },
  nds: {
    console: 'nds', language: CDS_NDS_LANGUAGE, format: 'nds-ar', cpu: 'arm9',
    directives: NDS_DIRECTIVES, preprocessor: NDS_PREPROCESSOR, mnemonics: NDS_MNEMONICS, registers: NDS_REGISTERS,
    dollarRegisters: false, labelSpaces: ['ee', 'arm9', 'arm7'],
  },
};

export const CDS_LANGUAGES = Object.values(CDS_DIALECTS).map(d => d.language);

/** Whether a console has a CDS dialect (its emulator compiles scripts). */
export function hasCds(consoleId: string | undefined): boolean {
  return !!consoleId && consoleId in CDS_DIALECTS;
}

/** A line of the DS dialect only: `cpu arm9|arm7`, `arm` or `thumb` on its own. */
const DS_LINE = /^\s*(?:cpu\s+arm[79]|arm|thumb)\s*(?:(?:\/\/|;|@).*)?$/im;
/** A line of the PS2 dialect only: an R5900 register that is not also hex (`$v0`, `$sp`, `$ra`). */
const PS2_LINE = /\$(?:zero|at|v[01]|t\d|s[0-7]|k[01]|gp|sp|ra)\b/i;

/** The console a script is for: from a line only one dialect has, else `fallback` (the workspace's or connected
 *  console, when it has a dialect), else the PS2. */
export function scriptConsole(source: string, fallback?: string): string {
  if (DS_LINE.test(source)) { return 'nds'; }
  if (PS2_LINE.test(source)) { return 'ps2'; }
  return hasCds(fallback) ? fallback! : 'ps2';
}

const CODE_LINE = /^[0-9a-f]{8}[\s:]+[0-9a-f]{8}$/i;

/** Whether a cheat's source is a script rather than plain codes: some line is not a code and starts like a
 *  statement (a word, a `:label` or a brace). Codes with typos stay codes, so their format reports them. */
export function looksLikeScript(source: string): boolean {
  return source.split(/\r?\n/).some(raw => {
    const line = raw.replace(/(\/\/|;).*$/, '').trim();
    return !!line && !CODE_LINE.test(line) && /^[a-z_:{}]/i.test(line);
  });
}
