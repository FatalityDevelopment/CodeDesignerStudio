// AI control of the workbench: the studio MCP server's tools (server/src/mcp/studio.ts) arrive over the workbench
// socket and run here, on the real UI, so Claude in the chat can look at and use everything the user can: read the
// screen (ui_state, ui_snapshot), click, type, press keys, scroll, pick options, run commands and open editors.
// Every action answers what it changed, so the AI can tell its click did something.

import { allCommands, executeCommand, isEnabled, searchCommands } from '../../platform/commands';
import { viewContainer, viewContainers } from '../../platform/contributions';
import { keybindingFor } from '../../platform/keybindings';
import { notifications } from '../../platform/notifications';
import { quickInput } from '../../platform/quickInput';
import { onWorkbenchMessage, sendWorkbench } from '../../platform/workbenchSocket';
import * as editorService from '../../workbench/editorService';
import { layout } from '../../workbench/layout';
import { openFile } from '../files/files';
import { description, paused, status } from '../console/consoleService';
import { showDisassembly } from '../console/disassemblyEditor';
import { showMemory } from '../console/memoryEditor';
import { openMemoryDump } from '../console/memoryDump';
import { click, hover, press, scroll, select, type } from './actions';
import { announce, pointAt, toolCaption } from './aiPointer';
import { DEVICE_TOOLS, runDeviceTool } from './deviceTools';
import { describe, elementOf, regionRoots, snapshot, type Region } from './snapshot';

type Args = Record<string, unknown>;

const num = (v: unknown): number | undefined => (typeof v === 'number' && Number.isFinite(v) ? v : undefined);
const text = (v: unknown): string | undefined => (typeof v === 'string' && v.trim() ? v : undefined);

/** An address as typed: hex, with or without 0x. */
export function parseAddress(v: unknown): number {
  if (typeof v === 'number' && Number.isFinite(v)) { return v; }
  const s = String(v ?? '').trim().replace(/^0x/i, '').replace(/[_\s]/g, '');
  if (!/^[0-9a-f]{1,16}$/i.test(s)) { throw new Error(`"${String(v)}" is not a hex address.`); }
  return parseInt(s, 16);
}

function ref(args: Args, required = true): Element | null {
  const n = num(args.ref);
  if (n === undefined) {
    if (required) { throw new Error('Which element? Pass a ref from ui_snapshot.'); }
    return null;
  }
  return elementOf(n);
}

/** Lets the UI react (renders, effects) before looking again. Timers, not animation frames: a window in the
 *  background gets no frames, and the AI works while the user may be elsewhere. */
const settle = (ms = 80) => new Promise<void>(resolve => setTimeout(resolve, ms));

function editorsLine(): string {
  const a = editorService.activeInput();
  return a ? `active editor: ${a.title} (${a.typeId} ${a.resource})` : 'no editor is open';
}

/** What an action changed: the active editor, an overlay that is open, the focus. */
function after(before: { editor?: string; overlay: string }): string {
  const now = overlays();
  const a = editorService.activeInput();
  const parts: string[] = [];
  const editor = a ? `${a.typeId}:${a.resource}` : undefined;
  if (editor !== before.editor) { parts.push(a ? `opened or switched to ${a.title} (${a.typeId})` : 'closed the last editor'); }
  if (now !== before.overlay) { parts.push(now ? `now showing: ${now}` : 'closed what was open on top'); }
  parts.push(`focus: ${describe(document.activeElement)}`);
  return parts.join('; ');
}

function overlays(): string {
  return regionRoots('overlay').map(el => {
    if (el.matches('.quick-input')) { return `quick input "${(el.querySelector('input') as HTMLInputElement | null)?.placeholder ?? ''}"`; }
    if (el.matches('.menu')) { return `menu (${[...el.querySelectorAll('[role^="menuitem"]')].map(m => (m as HTMLElement).innerText.replace(/\s+/g, ' ').trim()).filter(Boolean).slice(0, 12).join(', ')})`; }
    if (el.matches('.notification')) { return `notification "${(el as HTMLElement).innerText.replace(/\s+/g, ' ').trim().slice(0, 120)}"`; }
    return `dialog "${(el as HTMLElement).innerText.replace(/\s+/g, ' ').trim().slice(0, 160)}"`;
  }).join('; ');
}

function state(): string {
  const s = editorService.editors();
  const l = layout();
  const lines: string[] = [];
  s.groups.forEach((g, i) => {
    lines.push(`editor group ${i + 1}${g.id === s.activeGroupId ? ' (active)' : ''}:`);
    for (const t of g.tabs) {
      lines.push(`  ${t.key === g.activeKey ? '*' : ' '} ${t.input.title} — ${t.input.typeId} ${t.input.resource}${t.dirty ? ' (unsaved)' : ''}${t.input.description && t.input.description !== t.input.resource ? ` · ${t.input.description}` : ''}`);
    }
    if (!g.tabs.length) { lines.push('    (empty)'); }
  });
  const container = (id: string | null, location: 'sidebar' | 'panel' | 'auxiliarybar') =>
    (id ? viewContainer(id)?.title ?? id : viewContainers(location)[0]?.title ?? 'none');
  lines.push(`side bar: ${l.sideBarVisible ? container(l.sideBarContainer, 'sidebar') : 'hidden'}`);
  lines.push(`panel: ${l.panelVisible ? container(l.panelContainer, 'panel') : 'hidden'}`);
  lines.push(`secondary side bar: ${l.auxiliaryBarVisible ? container(l.auxiliaryBarContainer, 'auxiliarybar') : 'hidden'}`);
  lines.push(`focus: ${describe(document.activeElement)}`);
  const over = overlays();
  if (over) { lines.push(`on top: ${over}`); }
  if (quickInput()) { lines.push('a quick input is open (type into it, or press Escape)'); }
  const recent = notifications().slice(-3);
  if (recent.length) { lines.push(`notifications: ${recent.map(n => `[${n.severity}] ${n.message}`).join(' | ')}`); }
  const st = status();
  const d = description();
  const p = paused();
  lines.push(`emulator: ${st.state}${d ? ` · ${d.system.name}` : ''}${st.state === 'connected' ? (p ? ` · paused (${p.reason}) at ${Object.entries(p.pcs).map(([c, pc]) => `${c} ${pc.toString(16).padStart(8, '0')}`).join(', ')}` : ' · running') : ''}`);
  return lines.join('\n');
}

function commands(query?: string): string {
  const list = query ? searchCommands(allCommands(), query) : allCommands();
  return list.slice(0, 300).map(c => {
    const key = keybindingFor(c.id);
    return `${c.id} — ${c.category ? `${c.category}: ` : ''}${c.title}${key ? ` [${key}]` : ''}${isEnabled(c) ? '' : ' (not now)'}`;
  }).join('\n') || 'No command matches.';
}

async function open(args: Args): Promise<string> {
  const path = text(args.path);
  const view = text(args.view);
  if (path && args.dump) {
    const dump = await openMemoryDump(path, args.base !== undefined ? parseAddress(args.base) : undefined);
    await settle(300);
    return `Opened the dump ${path} as CPU and memory space ${dump.id} (${dump.size.toLocaleString()} bytes from 0x${dump.base.toString(16)}). ${editorsLine()}`;
  }
  if (path) {
    openFile(path, { pinned: true });
    await settle(200);
    return editorsLine();
  }
  if (view === 'disassembly' || view === 'memory') {
    const address = args.address !== undefined ? parseAddress(args.address) : undefined;
    if (view === 'disassembly') { showDisassembly(text(args.cpu), address); } else { showMemory(text(args.space), address); }
    await settle(200);
    return editorsLine();
  }
  throw new Error('Open what? Pass path (dump: true for a memory dump), or view with address.');
}

/** Runs one tool; what it answers goes back to the AI. */
export async function runTool(tool: string, args: Args): Promise<string> {
  const before = { editor: (() => { const a = editorService.activeInput(); return a ? `${a.typeId}:${a.resource}` : undefined; })(), overlay: overlays() };
  switch (tool) {
    case 'ui_state': return state();
    case 'ui_snapshot': return snapshot((text(args.region) ?? 'all') as Region, num(args.max_chars) ?? 20000);
    case 'ui_click': {
      const el = ref(args)!;
      await pointAt(el, `${args.right ? 'Right-clicking' : args.double ? 'Double-clicking' : 'Clicking'} ${describe(el)}`);
      click(el, { right: !!args.right, double: !!args.double });
      break;
    }
    case 'ui_hover': {
      const el = ref(args)!;
      await pointAt(el, `Pointing at ${describe(el)}`);
      hover(el);
      break;
    }
    case 'ui_type': {
      const el = ref(args, false);
      const typed = String(args.text ?? '');
      const what = `Typing "${typed.length > 40 ? `${typed.slice(0, 40)}…` : typed}"${args.submit ? ' and pressing Enter' : ''}`;
      if (el) { await pointAt(el, `${what} into ${describe(el)}`); } else { announce(what); }
      type(el, typed, { clear: !!args.clear, submit: !!args.submit });
      break;
    }
    case 'ui_key': {
      const el = ref(args, false);
      const keys = String(args.keys ?? '');
      const what = `Pressing ${keys}${(num(args.repeat) ?? 1) > 1 ? ` ×${num(args.repeat)}` : ''}`;
      if (el) { await pointAt(el, what); } else { announce(what); }
      press(keys, el ?? document.activeElement ?? document.body, num(args.repeat) ?? 1);
      break;
    }
    case 'ui_scroll': {
      const target = ref(args, false) ?? regionRoots('editor')[0] ?? document.body;
      await pointAt(target, `Scrolling ${(num(args.dy) ?? 0) < 0 || (num(args.dx) ?? 0) < 0 ? 'back' : 'on'} in ${describe(target)}`);
      scroll(target, num(args.dx) ?? 0, num(args.dy) ?? 0);
      break;
    }
    case 'ui_select': {
      const el = ref(args)!;
      await pointAt(el, `Choosing "${String(args.value ?? '')}" in ${describe(el)}`);
      const picked = select(el, String(args.value ?? ''));
      await settle();
      return `Chose "${picked}". ${after(before)}`;
    }
    case 'ui_commands': return commands(text(args.query));
    case 'ui_run_command': {
      const id = String(args.id ?? '');
      const command = allCommands().find(c => c.id === id);
      if (!command) { throw new Error(`No command ${id}: look with ui_commands.`); }
      if (!isEnabled(command)) { throw new Error(`${command.title} cannot run now.`); }
      announce(`Running ${command.category ? `${command.category}: ` : ''}${command.title}`);
      // Commands may wait on the user (a quick pick); answer once it has started, not when it ends.
      const running = executeCommand(id, ...(Array.isArray(args.args) ? args.args : []));
      await Promise.race([running, settle(300)]);
      await settle();
      return `Ran ${command.title}. ${after(before)}`;
    }
    case 'ui_open': {
      announce(`Opening ${text(args.path) ?? `${text(args.view) ?? ''} at ${String(args.address ?? '')}`}`);
      return open(args);
    }
    case 'ui_close': {
      if (args.all) { await editorService.closeAllEditors(); } else { await editorService.closeActiveEditor(); }
      await settle();
      return editorsLine();
    }
    case 'ui_wait': {
      await new Promise(r => setTimeout(r, Math.max(0, Math.min(num(args.ms) ?? 500, 10_000))));
      return state();
    }
    default:
      if (DEVICE_TOOLS.has(tool)) {
        announce(toolCaption(tool, args));
        return runDeviceTool(tool, args);
      }
      throw new Error(`No UI tool ${tool}.`);
  }
  await settle();
  return `Done. ${after(before)}`;
}

export function activateUiControl(): void {
  onWorkbenchMessage('ui', m => {
    const id = m.id;
    void runTool(String(m.tool), (m.args ?? {}) as Args)
      .then(result => sendWorkbench({ type: 'ui-result', id, result }))
      .catch(err => sendWorkbench({ type: 'ui-result', id, error: (err as Error).message ?? String(err) }));
  });
}
