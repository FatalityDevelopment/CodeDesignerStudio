// The pack loader. Every enabled pack's declarations (its console, emulators, settings, launch configurations)
// apply as soon as the packs are listed; its script, if it has one, is imported only when one of its activation
// events happens (an emulator for its console connects, one of its workspaces opens, a file it handles opens), so
// packs for consoles you do not use never run. Disabling a pack takes all of it back without a reload.

import * as React from 'react';
import { effect, signal, untracked } from '../../base/signals';
import { toDisposable, type Disposable } from '../../base/disposable';
import { registerCheatFormat } from '../../platform/cheats';
import { executeCommand, registerCommand } from '../../platform/commands';
import { getSetting, registerConfiguration, updateSetting } from '../../platform/configuration';
import {
  registerConsole, registerLaunchConfigurations, emulatorPath, setEmulatorPath,
} from '../../platform/consoles';
import {
  registerEditorType, registerFileEditor, registerStatusItem, registerView, registerViewContainer,
} from '../../platform/contributions';
import * as notifications from '../../platform/notifications';
import { showQuickPick, showInputBox } from '../../platform/quickInput';
import * as editors from '../../workbench/editorService';
import { cdp, description, modules, pauseCount, status } from '../console/consoleService';
import { createLabelSet } from '../console/labels';
import { registerHardwareMap } from '../console/hardwareMap';
import { activeWorkspace } from '../console/consoleWorkspace';
import {
  activationEvents, configurationFromManifest, consoleFromManifest, globMatches, matchesActivation, type InstalledPack,
} from './manifest';
import { confirm } from '../../platform/dialogs';
import { registerMediaBrowser } from '../../platform/mediaBrowsers';
import { showFileDialog } from '../../platform/fileDialog';
import { basename, fs, joinPath } from '../../platform/fileSystem';

export const DISABLED_SETTING = 'console.disabledPacks';

/** Every pack the server lists, enabled or not. */
export const packs = signal<InstalledPack[]>([]);
export const packsError = signal<string | null>(null);
/** True once the server has listed the packs. */
export const packsLoaded = signal(false);
/** Packs whose script has been imported and activated, and any that failed. */
export const activated = signal<Record<string, 'active' | 'activating' | { error: string }>>({});

interface Applied {
  pack: InstalledPack;
  /** Its declarations. */
  declarations: Disposable[];
  /** What its script registered. */
  subscriptions: Disposable[];
  deactivate?: () => void;
}
const applied = new Map<string, Applied>();
/** Every activation event so far, so a pack enabled later still activates for what already happened. */
const fired = new Set<string>();

export function isPackEnabled(id: string): boolean {
  return !(getSetting<string[]>(DISABLED_SETTING) ?? []).includes(id);
}

export async function setPackEnabled(id: string, enabled: boolean): Promise<void> {
  const disabled = new Set(getSetting<string[]>(DISABLED_SETTING) ?? []);
  if (enabled) { disabled.delete(id); } else { disabled.add(id); }
  await updateSetting(DISABLED_SETTING, disabled.size ? [...disabled].sort() : undefined);
}

export async function refreshPacks(): Promise<void> {
  try {
    const res = await fetch('/api/packs');
    if (!res.ok) { throw new Error(`The server did not list the packs (${res.status}).`); }
    packs.set(await res.json());
    packsError.set(null);
    packsLoaded.set(true);
  } catch (err) {
    packsError.set((err as Error).message);
  }
}

async function post(path: string, body: unknown): Promise<any> {
  const res = await fetch(path, { method: 'POST', body: JSON.stringify(body) });
  const out = await res.json().catch(() => ({}));
  if (!res.ok) { throw new Error(out.error ?? `${path} failed (${res.status})`); }
  return out;
}

export async function installPackFrom(folder: string): Promise<InstalledPack> {
  const pack = await post('/api/packs/install', { path: folder }) as InstalledPack;
  // A reinstalled pack's new script loads in place of the old one.
  takeBack(pack.id);
  await refreshPacks();
  return pack;
}

export async function uninstallPack(id: string): Promise<void> {
  await post('/api/packs/uninstall', { id });
  takeBack(id);
  await refreshPacks();
}

// ------------------------------------------------------------------ applying packs

function takeBack(id: string): void {
  const a = applied.get(id);
  if (!a) { return; }
  applied.delete(id);
  try { a.deactivate?.(); } catch (err) { console.error(`${id}: deactivate failed`, err); }
  for (const d of [...a.subscriptions, ...a.declarations].reverse()) { d.dispose(); }
  activated.update(s => { const { [id]: _, ...rest } = s; return rest; });
}

function apply(pack: InstalledPack, order: number): void {
  const m = pack.manifest;
  const declarations: Disposable[] = [registerConsole(consoleFromManifest(m, file => packUrl(pack.id, file), file => joinPath(pack.dir, file)))];
  const config = configurationFromManifest(m, 30 + order);
  if (config) { declarations.push(registerConfiguration(config)); }
  if (m.contributes?.launchConfigurations?.length) { declarations.push(registerLaunchConfigurations(m.contributes.launchConfigurations.map(l => ({ ...l, console: m.console.id })))); }
  for (const f of m.contributes?.fileEditors ?? []) {
    declarations.push(registerFileEditor({
      id: `${pack.id}:${f.editor}`,
      matches: path => globMatches(f.pattern, path),
      folders: f.folders,
      input: path => ({ typeId: f.editor, resource: path, title: basename(path), icon: f.icon ?? 'file-binary', description: path }),
    }));
  }
  for (const h of m.contributes?.hardwareMaps ?? []) {
    declarations.push(registerHardwareMap({ system: m.console.id, url: packUrl(pack.id, h.file), from: `${m.name} pack` }));
  }
  applied.set(pack.id, { pack, declarations, subscriptions: [] });
  for (const event of fired) {
    if (matchesActivation(activationEvents(m), event)) { void activate(pack.id); break; }
  }
}

/** Brings the applied packs in line with the list and the disabled setting. */
function sync(): void {
  const list = packs();
  const disabled = new Set(getSetting<string[]>(DISABLED_SETTING) ?? []);
  untracked(() => {
    const wanted = list.filter(p => !p.problems.length && !disabled.has(p.id));
    for (const [id, a] of applied) {
      const next = wanted.find(p => p.id === id);
      // Gone, disabled, or a different copy (reinstalled, or a user pack in place of the shipped one).
      if (!next || next.dir !== a.pack.dir || next.manifest.version !== a.pack.manifest.version) { takeBack(id); }
    }
    wanted.forEach((p, i) => { if (!applied.has(p.id)) { apply(p, i); } });
  });
}

/** Packs whose script is being imported and started, so a second caller waits for the same start. */
const starting = new Map<string, Promise<void>>();

/** Imports and activates a pack's script (once). */
export function activate(id: string): Promise<void> {
  const pending = starting.get(id);
  if (pending) { return pending; }
  const start = startPack(id).finally(() => starting.delete(id));
  starting.set(id, start);
  return start;
}

async function startPack(id: string): Promise<void> {
  const a = applied.get(id);
  if (!a?.pack.manifest.main || activated()[id]) { return; }
  activated.update(s => ({ ...s, [id]: 'activating' }));
  try {
    const url = packUrl(id, a.pack.manifest.main);
    const module = await import(/* @vite-ignore */ url);
    if (applied.get(id) !== a) { return; } // disabled while it loaded
    await module.activate?.(packApi(a));
    a.deactivate = typeof module.deactivate === 'function' ? module.deactivate : undefined;
    activated.update(s => ({ ...s, [id]: 'active' }));
  } catch (err) {
    const message = (err as Error).message ?? String(err);
    activated.update(s => ({ ...s, [id]: { error: message } }));
    notifications.error(`The ${a.pack.manifest.name} pack did not start: ${message}`);
  }
}

/** Where a pack's file is served (its script, its pictures). */
export function packUrl(id: string, file: string): string {
  return `/api/packs/${encodeURIComponent(id)}/files/${file.split(/[\\/]/).map(encodeURIComponent).join('/')}`;
}

/** Records an activation event and activates the packs it wakes. */
export function fireActivation(event: string): void {
  if (fired.has(event)) { return; }
  fired.add(event);
  for (const [id, a] of applied) {
    if (matchesActivation(activationEvents(a.pack.manifest), event)) { void activate(id); }
  }
}

/** Activates the packs an event wakes and waits until they have started (or failed to). */
export async function activateFor(event: string): Promise<void> {
  fired.add(event);
  const waking = [...applied].filter(([, a]) => matchesActivation(activationEvents(a.pack.manifest), event)).map(([id]) => activate(id));
  await Promise.all(waking);
}

/**
 * What a pack's script gets: the workbench's registries (everything it registers is taken back when the pack is
 * disabled or uninstalled), the connection to the emulator, and React to draw with.
 */
function packApi(a: Applied) {
  const track = <A extends unknown[], D extends Disposable>(register: (...args: A) => D) => (...args: A): D => {
    const d = register(...args);
    a.subscriptions.push(d);
    return d;
  };
  return {
    pack: { id: a.pack.id, version: a.pack.manifest.version, dir: a.pack.dir, url: (file: string) => packUrl(a.pack.id, file) },
    React,
    h: React.createElement,
    commands: { register: track(registerCommand), execute: executeCommand },
    views: { registerContainer: track(registerViewContainer), register: track(registerView) },
    editors: { registerType: track(registerEditorType), registerFileEditor: track(registerFileEditor), open: editors.openEditor },
    statusBar: { register: track(registerStatusItem) },
    cheats: { registerFormat: track(registerCheatFormat) },
    /** Readers of the console's save media (memory cards, hard disk images) for the AI's media tools. */
    media: { registerBrowser: track(registerMediaBrowser) },
    settings: { get: getSetting, update: updateSetting },
    notifications: { info: notifications.info, warn: notifications.warn, error: notifications.error },
    input: { quickPick: showQuickPick, inputBox: showInputBox, confirm, file: showFileDialog },
    files: {
      read: async (path: string) => (await fs.read(path)).bytes,
      /** Up to `length` bytes of a file from `offset`, for disk images too big to read whole. */
      readRange: async (path: string, offset: number, length: number) => (await fs.readRange(path, offset, length)).bytes,
      write: (path: string, bytes: Uint8Array) => fs.write(path, bytes, { create: true }),
      stat: fs.stat,
      list: fs.list,
      mkdir: fs.mkdir,
      /** Deletes a file, or a folder and everything in it. */
      delete: fs.delete,
    },
    emulators: { path: emulatorPath, setPath: setEmulatorPath },
    target: { status, description, modules, pauseCount, call: cdp },
    /** Label sets in a layer ("modules", "os"…); taken back with the pack. */
    labels: { createSet: track(createLabelSet) },
    /** Runs fn now and whenever a signal it read changes (target.status, target.modules…), until the pack goes. */
    effect: (fn: () => void) => { const ref = effect(fn); a.subscriptions.push(toDisposable(() => ref.destroy())); },
    /** Adds something to take back with the pack. */
    subscribe: (d: Disposable | (() => void)) => { a.subscriptions.push(typeof d === 'function' ? toDisposable(d) : d); },
  };
}

export type PackApi = ReturnType<typeof packApi>;

/** Lists the packs, applies them, and starts following what activates them. */
export async function startPacks(): Promise<void> {
  effect(sync);
  // The connected console, the open workspace's console, and opened files.
  effect(() => {
    const id = status().state === 'connected' ? description()?.system.id : undefined;
    if (id) { fireActivation(`onConsole:${id}`); }
  });
  effect(() => {
    const ws = activeWorkspace();
    if (ws) { fireActivation(`onWorkspace:${ws.workspace.console}`); }
  });
  effect(() => {
    for (const input of editors.openInputs()) {
      if (/^[a-z]:[\\/]|^\//i.test(input.resource)) { fireActivation(`onOpenFile:${input.resource}`); }
    }
  });
  fireActivation('onStartup');
  await refreshPacks();
}
