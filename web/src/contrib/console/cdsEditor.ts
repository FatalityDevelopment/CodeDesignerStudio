// CDS in the editor: the languages (highlighting, completion of instructions, registers, directives and labels; one
// per console's dialect), diagnostics from the emulator's compiler as you type, and Compile (codes to the output) and
// Apply (asserts checked, the codes as one cheat, breakpoints and watchpoints set) over the Console Debug Protocol.
// A script compiles with the emulator of its console: the one its own lines name (`thumb`, `cpu arm7`: the DS), else
// the open workspace's or the connected console.

import type * as Monaco from 'monaco-editor';
import { effect, untracked } from '../../base/signals';
import { registerCommand } from '../../platform/commands';
import { registerEditorTitleAction } from '../../platform/contributions';
import { dirname } from '../../platform/fileSystem';
import { error as showError, info } from '../../platform/notifications';
import { getChannel } from '../../platform/output';
import * as editors from '../../workbench/editorService';
import { FILE_EDITOR, fileState, whenMonacoLoads, type MonacoApi } from '../files/textFiles';
import {
  CDS_DIALECTS, CDS_LANGUAGES, CDS_NDS_LANGUAGE, CDS_XBOX_LANGUAGE, NDS_LANGUAGE_CONFIGURATION, NDS_MONARCH,
  scriptConsole, XBOX_LANGUAGE_CONFIGURATION, XBOX_MONARCH, type CdsDialect,
} from './cdsDialects';
import {
  applyPlan, assertHolds, CDS_LANGUAGE, LANGUAGE_CONFIGURATION, labelsIn, markersFor, MONARCH, resultText, type CdsResult,
} from './cdsLanguage';
import { fromBase64 } from './cdp';
import { cdp, description, launchConfigurations, resolveConfig, status } from './consoleService';
import { activeWorkspace, workspaceLaunch } from './consoleWorkspace';
import { refreshBreakpoints } from './debugModel';
import { setSpace } from './labelModel';
import { gameLabelsFolder, labelGame, labelSets } from './labelSets';

export const CDS_CHANNEL = 'CDS';
const MARKER_OWNER = 'cds';
const CHECK_DELAY_MS = 400;

/** The console a script without lines of its own dialect is for: the open workspace's, else the connected one. */
function defaultConsole(): string | undefined {
  return activeWorkspace()?.workspace.console ?? description()?.system.id;
}

/** The console whose emulator compiles a script ("ps2", "nds"). */
export function consoleOfScript(source: string): string {
  return scriptConsole(source, defaultConsole());
}

/** The emulator that compiles a console's scripts: the open workspace's when it is that console's, else the
 *  console's first launch configuration. */
async function compilerProgram(consoleId: string): Promise<string | undefined> {
  const active = activeWorkspace();
  const config = active && active.workspace.console === consoleId
    ? workspaceLaunch(active.path, active.workspace)
    : launchConfigurations(consoleId)[0];
  if (!config) { return undefined; }
  const resolved = await resolveConfig({ ...config, args: [], cwd: undefined });
  return resolved?.program || undefined;
}

/** Compiles `source` (from `path`, for its includes) with the compiler of its console's emulator. */
export async function compileCds(
  source: string, path: string | undefined, mode: 'check' | 'compile', consoleId = consoleOfScript(source),
): Promise<CdsResult> {
  const program = await compilerProgram(consoleId);
  if (!program) {
    throw new Error(`No ${consoleId === 'nds' ? 'DS' : consoleId.toUpperCase()} emulator to compile with: open a console workspace or add a launch configuration.`);
  }
  const res = await fetch('/api/console/cds', {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ program, mode, source, dir: path ? dirname(path) : undefined, labels: gameLabelsFolder() ?? undefined }),
  });
  const body = await res.json();
  if (!res.ok) { throw new Error(body.error ?? `HTTP ${res.status}`); }
  return body as CdsResult;
}

function modelPath(model: Monaco.editor.ITextModel): string | undefined {
  return model.uri.scheme === 'file' ? model.uri.fsPath : undefined;
}

function setMarkers(monaco: MonacoApi, model: Monaco.editor.ITextModel, result: CdsResult): void {
  const lines = model.getLineCount();
  const markers = markersFor(result.diagnostics.filter(d => d.line <= lines), l => model.getLineContent(l));
  monaco.editor.setModelMarkers(model, MARKER_OWNER, markers.map(m => ({
    ...m, severity: m.severity === 'error' ? monaco.MarkerSeverity.Error : monaco.MarkerSeverity.Warning,
  })));
}

/** Checks CDS models as they change, a moment after typing stops. */
function followModels(monaco: MonacoApi): void {
  const timers = new Map<string, ReturnType<typeof setTimeout>>();
  let failedOnce = false;
  const check = (model: Monaco.editor.ITextModel) => {
    const key = model.uri.toString();
    clearTimeout(timers.get(key));
    if (model.isDisposed() || !CDS_LANGUAGES.includes(model.getLanguageId())) { return; }
    timers.set(key, setTimeout(() => {
      timers.delete(key);
      if (model.isDisposed()) { return; }
      // The dialect follows the script: switching the language checks it again.
      const dialect = CDS_DIALECTS[consoleOfScript(model.getValue())];
      if (dialect.language !== model.getLanguageId()) { monaco.editor.setModelLanguage(model, dialect.language); return; }
      const version = model.getVersionId();
      compileCds(model.getValue(), modelPath(model), 'check', dialect.console).then(result => {
        if (!model.isDisposed() && model.getVersionId() === version) { setMarkers(monaco, model, result); }
      }, err => {
        // No compiler (no workspace yet, an older emulator): say so once, not on every keystroke.
        if (!failedOnce) { failedOnce = true; getChannel(CDS_CHANNEL).warn(`CDS diagnostics are off: ${(err as Error).message}`); }
      });
    }, CHECK_DELAY_MS));
  };
  const follow = (model: Monaco.editor.ITextModel) => {
    check(model);
    model.onDidChangeContent(() => check(model));
    model.onDidChangeLanguage(() => {
      if (!CDS_LANGUAGES.includes(model.getLanguageId())) { monaco.editor.setModelMarkers(model, MARKER_OWNER, []); }
      check(model);
    });
  };
  monaco.editor.getModels().forEach(follow);
  monaco.editor.onDidCreateModel(follow);
  // A game's labels arrive once it boots (and change as they are edited): `:refs` may resolve now. Another
  // workspace or console may change a script's dialect.
  effect(() => {
    labelGame();
    labelSets();
    defaultConsole();
    untracked(() => monaco.editor.getModels().forEach(check));
  });
}

function registerLanguage(monaco: MonacoApi): void {
  monaco.languages.register({ id: CDS_LANGUAGE, extensions: ['.cds'], aliases: ['Code Designer Script', 'CDS'] });
  monaco.languages.setMonarchTokensProvider(CDS_LANGUAGE, MONARCH);
  monaco.languages.setLanguageConfiguration(CDS_LANGUAGE, LANGUAGE_CONFIGURATION);
  monaco.languages.register({ id: CDS_NDS_LANGUAGE, aliases: ['Code Designer Script (DS)', 'CDS (DS)'] });
  monaco.languages.setMonarchTokensProvider(CDS_NDS_LANGUAGE, NDS_MONARCH);
  monaco.languages.setLanguageConfiguration(CDS_NDS_LANGUAGE, NDS_LANGUAGE_CONFIGURATION);
  monaco.languages.register({ id: CDS_XBOX_LANGUAGE, aliases: ['Code Designer Script (Xbox)', 'CDS (Xbox)'] });
  monaco.languages.setMonarchTokensProvider(CDS_XBOX_LANGUAGE, XBOX_MONARCH);
  monaco.languages.setLanguageConfiguration(CDS_XBOX_LANGUAGE, XBOX_LANGUAGE_CONFIGURATION);
  for (const dialect of Object.values(CDS_DIALECTS)) { registerCompletion(monaco, dialect); }
  followModels(monaco);
}

function registerCompletion(monaco: MonacoApi, dialect: CdsDialect): void {
  monaco.languages.registerCompletionItemProvider(dialect.language, {
    triggerCharacters: [':', '$'],
    provideCompletionItems(model, position) {
      const word = model.getWordUntilPosition(position);
      const range = { startLineNumber: position.lineNumber, endLineNumber: position.lineNumber, startColumn: word.startColumn, endColumn: word.endColumn };
      const before = model.getLineContent(position.lineNumber).slice(0, word.startColumn - 1);
      const Kind = monaco.languages.CompletionItemKind;
      if (before.endsWith(':')) {
        // `:ref`: the script's labels, then the game's (from its label sets).
        const own = labelsIn(model.getValue()).map(name => ({ label: name, kind: Kind.Reference, insertText: name, range, detail: 'label in this script' }));
        const game = labelSets().filter(set => dialect.labelSpaces.includes(setSpace(set))).flatMap(set => set.entries)
          .filter(e => e.name && !e.address.includes(':'))
          .map(e => ({ label: e.name, kind: Kind.Variable, insertText: e.name, range, detail: `${e.type ?? 'Address'} ${e.address}` }));
        return { suggestions: [...own, ...game] };
      }
      const list = (words: string[], kind: Monaco.languages.CompletionItemKind, detail: string) =>
        words.map(w => ({ label: w, kind, insertText: w, range, detail }));
      if (before.endsWith('$')) { return { suggestions: dialect.dollarRegisters ? list(dialect.registers, Kind.Variable, 'register') : [] }; }
      const first = before.trim() === '';
      return {
        suggestions: first
          ? [...list(dialect.directives, Kind.Keyword, 'directive'), ...list(dialect.preprocessor, Kind.Keyword, 'preprocessor'), ...list(dialect.mnemonics, Kind.Function, 'instruction')]
          : list(dialect.registers, Kind.Variable, 'register'),
      };
    },
  });
}

/** The CDS file in the active editor, with its text (unsaved changes included). */
function activeScript(): { path: string; source: string } | undefined {
  const input = editors.activeInput();
  if (!input || input.typeId !== FILE_EDITOR || !input.resource.toLowerCase().endsWith('.cds')) { return undefined; }
  const state = fileState(input.resource);
  return state?.status === 'text' ? { path: input.resource, source: state.file.model.getValue() } : undefined;
}

async function compileActive(): Promise<{ path: string; result: CdsResult; dialect: CdsDialect } | undefined> {
  const script = activeScript();
  if (!script) { return undefined; }
  const dialect = CDS_DIALECTS[consoleOfScript(script.source)];
  const result = await compileCds(script.source, script.path, 'compile', dialect.console);
  const channel = getChannel(CDS_CHANNEL);
  channel.append(resultText(script.path.replace(/^.*[\\/]/, ''), result));
  channel.show();
  return { path: script.path, result, dialect };
}

/** Applies the active script to the running game; nothing is applied when it has errors or an assert fails. */
async function applyActive(): Promise<void> {
  const compiled = await compileActive();
  if (!compiled) { return; }
  const { path, result, dialect } = compiled;
  const name = path.replace(/^.*[\\/]/, '').replace(/\.cds$/i, '');
  if (result.errors) { showError(`${name} has errors and was not applied (see the CDS output).`); return; }
  const d = description();
  if (d && d.system.id !== dialect.console) {
    showError(`${name} is a script for the ${dialect.console === 'nds' ? 'DS' : dialect.console.toUpperCase()}; the game running is on the ${d.system.name}.`);
    return;
  }
  const plan = applyPlan(result);
  const cpuId = result.cpu ?? dialect.cpu;
  const cpu = d?.cpus.find(c => c.id === cpuId) ?? d?.cpus[0];
  if (!cpu) { showError('No CPU to apply to.'); return; }
  for (const a of plan.asserts) {
    const reply = await cdp<{ data: string }>('Memory', 'Read', { range: { space: cpu.code_space, address: a.address, length: 4 } });
    const b = fromBase64(reply.data);
    const found = b.length === 4 ? (b[0] | b[1] << 8 | b[2] << 16 | b[3] << 24) >>> 0 : undefined;
    if (found === undefined || !assertHolds(a.op, found, a.value)) {
      const shown = found === undefined ? 'nothing mapped' : `it holds ${found.toString(16).toUpperCase().padStart(8, '0')}`;
      showError(`${name} was not applied: the assert on line ${a.line} failed (${shown}).`);
      return;
    }
  }
  const channel = getChannel(CDS_CHANNEL);
  if (plan.cheat) {
    const reply = await cdp<{ errors?: Record<string, string> }>('Cheats', 'Add', { cheat: { name, format: dialect.format, code: plan.cheat, enabled: true } });
    for (const [line, e] of Object.entries(reply.errors ?? {})) { channel.warn(`${name}: code ${Number(line) + 1} not applied: ${e}`); }
  }
  for (const bp of plan.breakpoints) {
    await cdp('Breakpoints', 'Set', { breakpoint: { kind: 'BREAKPOINT_KIND_EXECUTE', cpu: cpu.id, address: { space: cpu.code_space, address: bp.address }, action: 'BREAKPOINT_ACTION_PAUSE', enabled: true } });
  }
  for (const w of plan.watchpoints) {
    await cdp('Breakpoints', 'Set', { breakpoint: { kind: `BREAKPOINT_KIND_${w.kind}`, cpu: cpu.id, address: { space: cpu.code_space, address: w.address }, length: w.size, action: 'BREAKPOINT_ACTION_PAUSE', enabled: true } });
  }
  if (plan.breakpoints.length || plan.watchpoints.length) { await refreshBreakpoints(); }
  for (const message of plan.logs) { channel.info(`${name}: ${message}`); }
  info(`Applied ${name}: ${result.codes?.length ?? 0} codes as the cheat "${name}"${plan.breakpoints.length + plan.watchpoints.length ? `, ${plan.breakpoints.length + plan.watchpoints.length} break/watchpoints` : ''}.`);
}

export function activateCds(): void {
  whenMonacoLoads(registerLanguage);
  const enabled = () => !!activeScript();
  registerCommand({
    id: 'cds.compile', title: 'Compile Script', category: 'CDS', enabled,
    run: () => compileActive().catch(err => showError(`Compile: ${(err as Error).message}`)),
  });
  registerCommand({
    id: 'cds.apply', title: 'Apply Script to the Game', category: 'CDS',
    enabled: () => enabled() && status().state === 'connected',
    run: () => applyActive().catch(err => showError(`Apply: ${(err as Error).message}`)),
  });
  const isScript = (input: { typeId: string; resource: string }) => input.typeId === FILE_EDITOR && input.resource.toLowerCase().endsWith('.cds');
  registerEditorTitleAction({ command: 'cds.compile', icon: 'gear', title: 'Compile Script', order: 1, when: isScript });
  registerEditorTitleAction({ command: 'cds.apply', icon: 'run', title: 'Apply Script to the Game', order: 2, when: isScript });
}
