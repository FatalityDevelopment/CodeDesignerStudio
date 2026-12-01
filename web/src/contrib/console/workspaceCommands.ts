// Console workspace commands: New Console Workspace, starting a workspace (launch, then insert its media and
// open its editors), and Save Current Setup (the media in the slots and the open editors, into the file).

import { executeCommand } from '../../platform/commands';
import { getSetting } from '../../platform/configuration';
import { consoleInfo, consoles, emulatorPath, setEmulatorPath, type ConsoleInfo, type EmulatorSpec } from '../../platform/consoles';
import { confirm } from '../../platform/dialogs';
import { showFileDialog } from '../../platform/fileDialog';
import { fs, joinPath } from '../../platform/fileSystem';
import { error as showError, info, warn } from '../../platform/notifications';
import { showInputBox, showQuickPick } from '../../platform/quickInput';
import * as editors from '../../workbench/editorService';
import { openFile } from '../files/files';
import { workspaceFolder } from '../files/workspace';
import { cdp, description, launch, refreshDescription, type TargetStatus } from './consoleService';
import {
  activeWorkspace, fromWorkspacePath, newWorkspace, readWorkspace, setActiveWorkspace, toWorkspacePath,
  workspaceExtension, workspaceLaunch, writeWorkspace, type ConsoleWorkspace,
} from './consoleWorkspace';
import { LAYOUT_EDITORS } from './workspaceEditor';
import { catalog, catalogEntry, detectEmulator, installEmulator, refreshCatalog } from '../packs/emulatorService';

async function exists(path: string): Promise<boolean> {
  return fs.stat(path).then(() => true, () => false);
}

/** Which of a console's emulators a new workspace uses: the only one, else asked (those set up first). */
async function pickEmulator(info_: ConsoleInfo): Promise<EmulatorSpec | undefined | null> {
  if (info_.emulators.length <= 1) { return info_.emulators[0]; }
  const ready = (e: EmulatorSpec) => !!emulatorPath(e.id);
  const picked = await showQuickPick(
    [...info_.emulators].sort((a, b) => Number(ready(b)) - Number(ready(a)))
      .map(e => ({ label: e.name, description: ready(e) ? emulatorPath(e.id) : 'not set up yet', detail: e.description, data: e })),
    `Which emulator runs this ${info_.name} workspace?`,
  );
  return picked ? picked.data as EmulatorSpec : null;
}

/** New Console Workspace: a console, a name, the game and firmware; written beside the project and opened. */
export async function createWorkspace(consoleId?: string): Promise<void> {
  const connectedConsole = description()?.system.id;
  let info_ = consoleId ? consoleInfo(consoleId) : undefined;
  if (!info_) {
    const list = consoles();
    if (!list.length) { warn('No console packs are enabled: turn one on in the Consoles view.'); return; }
    const picked = await showQuickPick(
      [...list].sort((a, b) => (a.id === connectedConsole ? -1 : b.id === connectedConsole ? 1 : 0))
        .map(c => ({ label: c.name, description: workspaceExtension(c.id), data: c })),
      'Which console is this workspace for?',
    );
    if (!picked) { return; }
    info_ = picked.data as ConsoleInfo;
  }
  const name = await showInputBox({ title: `Name the ${info_.name} workspace`, placeholder: 'SOCOM II', validate: v => (v.trim() ? undefined : 'Give it a name.') });
  if (!name?.trim()) { return; }
  const folder = workspaceFolder() ?? await showFileDialog({ title: 'Where should the workspace be kept?', folders: true, key: 'consoleWorkspace' });
  if (!folder) { return; }
  const path = joinPath(folder, `${name.trim().replace(/[<>:"/\\|?*]+/g, '-')}${workspaceExtension(info_.id)}`);
  if (await exists(path) && !(await confirm(`${path} already exists. Replace it?`, undefined, 'Replace'))) { return; }

  const emulator = await pickEmulator(info_);
  if (emulator === null) { return; }
  // Where the emulator is, once per machine (kept in Settings, not in the workspace, so it can be shared).
  if (emulator && !emulatorPath(emulator.id)) {
    const program = await showFileDialog({ title: `Where is ${emulator.name} (${emulator.programs?.join(', ') ?? 'its program'})?`, filters: [{ label: 'Programs', extensions: ['exe'] }], key: `emulator:${emulator.id}` });
    if (program) { await setEmulatorPath(emulator.id, program); }
    else { warn(`${emulator.name} is not set up: set it in the Consoles view before starting.`); }
  }
  const workspace: ConsoleWorkspace = newWorkspace(info_, name.trim(), emulator);
  const game = await showFileDialog({ title: `Choose the ${info_.name} game`, filters: info_.games.length ? [{ label: 'Games', extensions: info_.games }] : undefined, key: `game:${info_.id}` });
  if (game) { workspace.game = toWorkspacePath(path, game); }
  for (const f of info_.firmware) {
    // Often set already (Settings: Ps2Emulator: BIOS).
    const known = f.setting ? getSetting<string>(f.setting) : '';
    const file = known || await showFileDialog({ title: f.title, key: `firmware:${info_.id}:${f.name}` });
    if (file) { workspace.firmware![f.name] = toWorkspacePath(path, file); }
    else if (!f.optional) { warn(`No ${f.name} chosen: set it in the workspace before starting.`); }
  }
  await writeWorkspace(path, workspace);
  setActiveWorkspace(path, workspace);
  openFile(path, { pinned: true });
  info(`Created ${path}. Start (F5) runs it.`);
}

/** Starts a workspace: launches its emulator, then inserts its media and opens its editors. */
export async function startWorkspace(path: string): Promise<TargetStatus | undefined> {
  const { workspace, problems } = await readWorkspace(path);
  if (!workspace) { showError(`${path}: ${problems.join(' ')}`); return undefined; }
  setActiveWorkspace(path, workspace);
  if (!(await ensureEmulator(workspace))) { return undefined; }
  const next = await launch(workspaceLaunch(path, workspace));
  if (next.state !== 'connected') { return next; }
  // The description (its storage slots) is fetched when the connection comes up; wait for it here.
  await refreshDescription();
  await applyMedia(path, workspace);
  for (const id of workspace.layout?.editors ?? ['game']) {
    const editor = LAYOUT_EDITORS.find(e => e.id === id);
    if (editor) { await executeCommand(editor.command); }
  }
  return next;
}

/**
 * A workspace's console needs its pack, and its emulator needs to be on this machine: offers to enable, install or
 * point at it. False when the user left it unresolved.
 */
async function ensureEmulator(workspace: ConsoleWorkspace): Promise<boolean> {
  const info_ = consoleInfo(workspace.console);
  if (!info_) {
    const choice = await showQuickPick([{ label: 'Show Consoles', data: 'show' }],
      `No enabled pack is for "${workspace.console}". Enable or install its pack, then start again.`);
    if (choice) { await executeCommand('workbench.view.consoles'); }
    return false;
  }
  const id = workspace.emulator.id;
  if (!id || emulatorPath(id)) { return true; }
  const spec = info_.emulators.find(e => e.id === id);
  if (!spec) { return true; }
  const found = await detectEmulator(id, spec.programs ?? []);
  if (!catalog().length) { await refreshCatalog(); }
  const entry = catalogEntry(id);
  const choices = [
    ...found.map(f => ({ label: `Use ${f}`, description: 'found on this machine', data: { use: f } })),
    ...(entry?.available ? [{ label: `Install ${spec.name}`, description: entry.available?.version ?? '', data: { install: true } }] : []),
    { label: 'Use Existing…', description: `point at ${spec.programs?.join(' or ') ?? 'its program'}`, data: { pick: true } },
  ];
  const picked = await showQuickPick(choices, `${spec.name} is not set up on this machine.`);
  if (!picked) { return false; }
  const d = picked.data as { use?: string; install?: boolean; pick?: boolean };
  if (d.use) { await setEmulatorPath(id, d.use); return true; }
  if (d.install) {
    try {
      const installed = await installEmulator(id);
      info(`Installed ${spec.name} ${installed.version}.`);
      return true;
    } catch (err) { showError(`Installing ${spec.name}: ${(err as Error).message}`); return false; }
  }
  const program = await showFileDialog({ title: `Where is ${spec.name}?`, filters: [{ label: 'Programs', extensions: ['exe'] }], key: `emulator:${id}` });
  if (!program) { return false; }
  await setEmulatorPath(id, program);
  return true;
}

/** Inserts the workspace's media into their slots (creating cards that do not exist yet). */
async function applyMedia(path: string, workspace: ConsoleWorkspace): Promise<void> {
  const slots = description()?.storage ?? [];
  for (const [slotId, stored] of Object.entries(workspace.storage ?? {})) {
    const slot = slots.find(s => s.id === slotId);
    if (!slot) { warn(`This emulator has no storage slot ${slotId}; the workspace's ${stored} was not inserted.`); continue; }
    const file = fromWorkspacePath(path, stored);
    if (slot.current?.path && slot.current.path.toLowerCase() === file.toLowerCase()) { continue; }
    try {
      if (await exists(file)) { await cdp('Storage', 'Insert', { slot: slotId, path: file }); }
      else {
        // A file format its name ends in; else a folder (PCSX2's folder cards) when the slot takes them.
        const format = slot.formats.find(f => f.extensions.some(e => file.toLowerCase().endsWith(e.toLowerCase())))
          ?? slot.formats.find(f => !f.extensions.length) ?? slot.formats[0];
        await cdp('Storage', 'Create', { slot: slotId, path: file, format: format?.id ?? '', size: format?.sizes[0] ?? 0, insert: true });
        info(`Created ${stored} for ${slot.name}.`);
      }
    } catch (err) {
      showError(`${slot.name}: ${(err as Error).message}`);
    }
  }
  await refreshDescription();
}

/** Save Current Setup: the media in the slots and the open console editors, into the active workspace. */
export async function saveWorkspaceSetup(): Promise<void> {
  const active = activeWorkspace();
  // What is in the slots now, not as last described (media change without a new description).
  await refreshDescription();
  const d = description();
  if (!active || !d) { info('Start a console workspace first.'); return; }
  if (d.system.id !== active.workspace.console) { warn(`The running console is ${d.system.name}, not the workspace's.`); return; }
  const storage: Record<string, string> = {};
  for (const slot of d.storage) {
    if (slot.current?.path) { storage[slot.id] = toWorkspacePath(active.path, slot.current.path); }
  }
  const open = new Set(editors.editors().groups.flatMap(g => g.tabs.map(t => t.input.typeId)));
  const typeIds: Record<string, string> = { game: 'console.game', disassembly: 'console.disassembly', memory: 'console.memory', setup: 'console.setup' };
  const layout = { editors: LAYOUT_EDITORS.map(e => e.id).filter(id => open.has(typeIds[id])) };
  await writeWorkspace(active.path, { ...active.workspace, storage, layout: layout.editors.length ? layout : active.workspace.layout });
  info(`Saved the setup into ${active.workspace.name}.`);
}
