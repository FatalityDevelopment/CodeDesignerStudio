// The Consoles view, as VS Code's Extensions view: every console pack (shipped with Studio or installed), enabled
// or not, with its emulators' state; a page per pack with what it declares; Install from Folder, Enable, Disable
// and Uninstall. Packs contribute the consoles everything else works with (platform/consoles).

import { useEffect, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { executeCommand, registerCommand } from '../../platform/commands';
import { registerConfiguration } from '../../platform/configuration';
import { consoleInfo, emulatorPath, setEmulatorPath, type EmulatorSpec } from '../../platform/consoles';
import { registerEditorType, registerView, registerViewContainer } from '../../platform/contributions';
import { showContextMenu } from '../../platform/contextMenu';
import { confirm } from '../../platform/dialogs';
import { showFileDialog } from '../../platform/fileDialog';
import { fs } from '../../platform/fileSystem';
import { error as showError, info } from '../../platform/notifications';
import type { EditorInput } from '../../workbench/editors';
import * as editors from '../../workbench/editorService';
import { workspaceExtension } from '../console/consoleWorkspace';
import { activationEvents, type InstalledPack } from './manifest';
import {
  activated, DISABLED_SETTING, installPackFrom, isPackEnabled, packs, packsError, refreshPacks, setPackEnabled, startPacks,
  uninstallPack,
} from './packService';

const PACK_EDITOR = 'packs.details';

function packInput(id: string): EditorInput {
  const p = packs().find(x => x.id === id);
  return { typeId: PACK_EDITOR, resource: `pack:${id}`, title: p ? p.manifest.name : id, icon: 'game', description: 'Console pack' };
}

/** Whether each emulator's program is where its path says. */
type EmulatorState = 'missing' | 'found' | 'unset';

function useEmulatorState(list: EmulatorSpec[]): Record<string, EmulatorState> {
  const paths = list.map(e => emulatorPath(e.id));
  const [state, setState] = useState<Record<string, EmulatorState>>({});
  const key = paths.join('|');
  useEffect(() => {
    let live = true;
    const check = async (path: string): Promise<EmulatorState> => (!path ? 'unset' : fs.stat(path).then(() => 'found' as const, () => 'missing' as const));
    void Promise.all(list.map(async (e, i) => [e.id, await check(paths[i])] as const))
      .then(entries => { if (live) { setState(Object.fromEntries(entries)); } });
    return () => { live = false; };
  }, [key]);
  return state;
}

async function chooseEmulator(e: EmulatorSpec): Promise<void> {
  const current = emulatorPath(e.id);
  const path = await showFileDialog({
    title: `Where is ${e.name}?`, defaultPath: current || undefined, key: `emulator:${e.id}`,
    filters: [{ label: 'Programs', extensions: ['exe'] }],
  });
  if (!path) { return; }
  const name = path.split(/[\\/]/).pop()?.toLowerCase() ?? '';
  if (e.programs?.length && !e.programs.some(p => p.toLowerCase() === name)
    && !(await confirm(`${e.name} is usually ${e.programs.join(' or ')}. Use ${name} anyway?`, undefined, 'Use It'))) { return; }
  await setEmulatorPath(e.id, path);
}

function packMenu(event: React.MouseEvent, p: InstalledPack): void {
  const enabled = isPackEnabled(p.id);
  showContextMenu(event, [
    { label: 'Show Details', run: () => editors.openEditor(packInput(p.id)) },
    null,
    { label: enabled ? 'Disable' : 'Enable', run: () => void setPackEnabled(p.id, !enabled) },
    { label: 'Uninstall', disabled: p.location !== 'user', run: () => void executeCommand('packs.uninstall', p.id) },
    null,
    ...(p.manifest.emulators ?? []).map(e => ({ label: `Set ${e.name} Path…`, disabled: !enabled, run: () => void chooseEmulator(e) })),
  ]);
}

function PackRow({ pack }: { pack: InstalledPack }) {
  const m = pack.manifest;
  const enabled = isPackEnabled(pack.id);
  const emulators = m.emulators ?? [];
  const state = useEmulatorState(emulators);
  const ready = emulators.filter(e => state[e.id] === 'found');
  const broken = pack.problems.length > 0;
  return (
    <div className={`pack-row${enabled && !broken ? '' : ' disabled'}`} onClick={() => editors.openEditor(packInput(pack.id))}
      onContextMenu={e => packMenu(e, pack)} title={m.description}>
      <Codicon name={broken ? 'warning' : 'game'} />
      <div className="pack-text">
        <div className="pack-name">{m.name ?? pack.id} <span className="muted">{m.version}</span></div>
        <div className="pack-sub muted">
          {broken ? pack.problems[0]
            : !enabled ? 'Disabled'
              : ready.length ? `Ready: ${ready.map(e => e.name).join(', ')}`
                : emulators.length ? `Needs an emulator: ${emulators.map(e => e.name).join(' or ')}` : 'No emulator'}
        </div>
      </div>
      <button className="action" title="More Actions…" onClick={e => { e.stopPropagation(); packMenu(e, pack); }}><Codicon name="gear" /></button>
    </div>
  );
}

function ConsolesView() {
  const list = packs();
  const error = packsError();
  const [filter, setFilter] = useState('');
  const q = filter.trim().toLowerCase();
  const shown = list.filter(p => !q || `${p.manifest.name} ${p.id} ${p.manifest.description ?? ''}`.toLowerCase().includes(q));
  const enabled = shown.filter(p => isPackEnabled(p.id) && !p.problems.length);
  const rest = shown.filter(p => !enabled.includes(p));
  return (
    <div className="packs">
      <div className="packs-search"><input className="input" placeholder="Search consoles" value={filter} onChange={e => setFilter(e.target.value)} /></div>
      {error && <div className="run-empty run-error"><p>{error}</p></div>}
      {enabled.length > 0 && <div className="packs-heading">Enabled</div>}
      {enabled.map(p => <PackRow key={p.id} pack={p} />)}
      {rest.length > 0 && <div className="packs-heading">Disabled</div>}
      {rest.map(p => <PackRow key={p.id} pack={p} />)}
      {!shown.length && !error && <div className="run-empty"><p>{q ? 'No console matches.' : 'No console packs.'}</p></div>}
    </div>
  );
}

function PackDetails({ id }: { id: string }) {
  const pack = packs().find(p => p.id === id);
  if (!pack) { return <div className="accounts"><div className="accounts-inner"><h1>{id}</h1><p className="muted">This pack is not installed.</p></div></div>; }
  const m = pack.manifest;
  const enabled = isPackEnabled(id);
  const emulators = m.emulators ?? [];
  const state = useEmulatorState(emulators);
  const script = activated()[id];
  const settings = Object.keys(m.contributes?.configuration?.properties ?? {});
  const firmware = m.console.firmware ?? [];
  return (
    <div className="accounts">
      <div className="accounts-inner wide">
        <div className="mcp-title">
          <h1>{m.name}</h1>
          <span className="muted">{m.version}{m.publisher ? ` · ${m.publisher}` : ''} · {pack.location === 'builtin' ? 'shipped with Studio' : pack.overrides ? 'installed, in place of the shipped one' : 'installed'}</span>
          <span className="spacer" />
          <button className={`button${enabled ? ' secondary' : ''}`} onClick={() => void setPackEnabled(id, !enabled)}>{enabled ? 'Disable' : 'Enable'}</button>
          {pack.location === 'user' && <button className="button secondary" onClick={() => void executeCommand('packs.uninstall', id)}>Uninstall</button>}
          <button className="button secondary" disabled={!enabled} onClick={() => void executeCommand('console.newWorkspace', m.console.id)}><Codicon name="new-file" /> New Workspace…</button>
        </div>
        {m.description && <p>{m.description}</p>}
        {pack.problems.map(p => <div key={p} className="chat-notice error"><Codicon name="error" /><span>{p}</span></div>)}

        <section className="account-card">
          <header><Codicon name="debug-alt" /><h2>Emulators</h2><span className="muted">set up once per machine; each workspace picks one</span></header>
          {!emulators.length && <p className="muted">This pack names no emulator.</p>}
          {emulators.map(e => {
            const path = emulatorPath(e.id);
            const s = state[e.id];
            return (
              <div key={e.id} className="mcp-server">
                <div className="mcp-server-main">
                  <Codicon name={s === 'found' ? 'pass-filled' : s === 'missing' ? 'error' : 'circle-large-outline'} />
                  <div style={{ flex: 1, minWidth: 0 }}>
                    <div><strong>{e.name}</strong> <span className="muted">{e.description}</span></div>
                    <div className="muted pack-path">{path ? `${path}${s === 'missing' ? ' (not there)' : ''}` : `Not set up. Point Studio at ${e.programs?.join(' or ') ?? 'its program'}.`}</div>
                  </div>
                  <button className="button secondary" disabled={!enabled} onClick={() => void chooseEmulator(e)}>{path ? 'Change…' : 'Use Existing…'}</button>
                  {path && <button className="action" title="Forget this path" onClick={() => void setEmulatorPath(e.id, undefined)}><Codicon name="close" /></button>}
                </div>
              </div>
            );
          })}
        </section>

        <section className="account-card">
          <header><Codicon name="game" /><h2>Console</h2></header>
          <dl className="account-facts">
            <dt>Console id</dt><dd><code>{m.console.id}</code></dd>
            <dt>Workspaces</dt><dd><code>{workspaceExtension(m.console.id)}</code></dd>
            <dt>Games</dt><dd>{(m.console.games ?? []).map(g => <code key={g}>.{g}</code>)}</dd>
            <dt>Firmware</dt><dd>{firmware.length ? firmware.map(f => `${f.name}${f.optional ? ' (optional)' : ''}`).join(', ') : 'none'}</dd>
          </dl>
          {firmware.length > 0 && <p className="muted">BIOS and firmware are never downloaded or shipped: each workspace points at dumps from your own console.</p>}
        </section>

        <section className="account-card">
          <header><Codicon name="extensions" /><h2>What it adds</h2></header>
          <dl className="account-facts">
            <dt>Script</dt>
            <dd>{m.main
              ? <><code>{m.main}</code> <span className="muted">{script === 'active' ? 'running' : script === 'activating' ? 'starting' : typeof script === 'object' ? `failed: ${script.error}` : `starts on ${activationEvents(m).join(', ')}`}</span></>
              : <span className="muted">none (declarations only)</span>}</dd>
            <dt>Settings</dt><dd>{settings.length ? settings.map(s => <code key={s}>{s}</code>) : <span className="muted">none</span>}</dd>
            <dt>Launch</dt><dd>{m.contributes?.launchConfigurations?.length ? m.contributes.launchConfigurations.map(l => l.name).join(', ') : <span className="muted">none</span>}</dd>
            <dt>Folder</dt><dd><code>{pack.dir}</code></dd>
          </dl>
        </section>
      </div>
    </div>
  );
}

export function activatePacks(): void {
  registerConfiguration({
    id: 'packs', title: 'Consoles', order: 13, properties: {
      [DISABLED_SETTING]: {
        type: 'array', items: { type: 'string' }, default: [], order: 1,
        description: 'Console packs that are turned off (by pack id): their consoles, settings and scripts are left out. Enable and Disable in the Consoles view.',
      },
      'console.emulatorPaths': {
        type: 'object', default: {}, order: 2,
        description: 'Where each emulator is on this machine, by the id its pack gives it: {"px86": "C:\\\\PX86\\\\PX86.exe"}. Set with Use Existing… in the Consoles view. Workspaces start it as ${emulator:<id>}.',
      },
    },
  });
  registerViewContainer({ id: 'consoles', title: 'Consoles', icon: 'game', location: 'sidebar', order: 4 });
  registerView({
    id: 'packs.list', containerId: 'consoles', name: 'Console Packs', order: 0,
    render: () => <ConsolesView />,
    actions: [
      { command: 'packs.installFromFolder', icon: 'folder-opened', title: 'Install from Folder…' },
      { command: 'packs.refresh', icon: 'refresh', title: 'Refresh' },
    ],
  });
  registerEditorType({ typeId: PACK_EDITOR, render: input => <PackDetails id={input.resource.replace(/^pack:/, '')} /> });

  registerCommand({ id: 'packs.refresh', title: 'Refresh Console Packs', category: 'Consoles', run: refreshPacks });
  registerCommand({
    id: 'packs.installFromFolder', title: 'Install Console Pack from Folder…', category: 'Consoles',
    run: async () => {
      const folder = await showFileDialog({ title: 'Choose a console pack folder (with console.json)', folders: true, key: 'packFolder' });
      if (!folder) { return; }
      try {
        const pack = await installPackFrom(folder);
        info(`Installed the ${pack.manifest.name} pack.`);
        editors.openEditor(packInput(pack.id));
      } catch (err) { showError((err as Error).message); }
    },
  });
  registerCommand({
    id: 'packs.uninstall', title: 'Uninstall Console Pack…', category: 'Consoles',
    run: async (id?: unknown) => {
      const pack = packs().find(p => p.id === id);
      if (!pack || pack.location !== 'user') { return; }
      const restores = pack.overrides ? ' The shipped one comes back in its place.' : '';
      if (!(await confirm(`Uninstall the ${pack.manifest.name} pack? Its folder is deleted.${restores}`, undefined, 'Uninstall'))) { return; }
      try { await uninstallPack(pack.id); info(`Uninstalled the ${pack.manifest.name} pack.`); }
      catch (err) { showError((err as Error).message); }
    },
  });
  registerCommand({
    id: 'packs.show', title: 'Show Console Packs', category: 'Consoles',
    run: (id?: unknown) => { if (typeof id === 'string' && consoleInfo(id)) { editors.openEditor(packInput(consoleInfo(id)!.packId)); } },
  });

  void startPacks();
}
