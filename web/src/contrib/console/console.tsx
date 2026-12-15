// Emulators, as VS Code's Run and Debug: launch configurations, start / attach / stop, pause, continue and
// step, the Run side bar with what the target is, a status bar item, and the game view. Console-neutral: the
// target describes itself over the Console Debug Protocol.

import { PACKS_SETTINGS_SECTION } from '../packs/manifest';
import { CODE_PORTER, renderCodePorter, showCodePorter } from './codePorter';
import { renderSnapshotManager, showSnapshotManager, SNAPSHOT_MANAGER } from './snapshotManager';
import { codeViewOf } from './regionCode';
import { ARCHIVE_SETTING, CHEAT_ARCHIVE, renderCheatArchive, showCheatArchive } from './cheatArchive';
import { COMPATIBILITY, renderCompatibility, showCompatibility } from './compatibility';
import { ARTWORK_FOLDERS_SETTING, gameBySerial } from '../../platform/gameInfo';
import { GameCover } from './gameCover';
import { Codicon } from '../../base/Codicon';
import { executeCommand, registerCommand } from '../../platform/commands';
import { registerConfiguration } from '../../platform/configuration';
import { consoleInfo } from '../../platform/consoles';
import { registerEditorType, registerFileEditor, registerStatusItem, registerView, registerViewContainer } from '../../platform/contributions';
import { registerKeybinding } from '../../platform/keybindings';
import { error as showError, info } from '../../platform/notifications';
import { getChannel } from '../../platform/output';
import { showFileDialog } from '../../platform/fileDialog';
import { showInputBox, showQuickPick } from '../../platform/quickInput';
import * as editors from '../../workbench/editorService';
import { updateLayout } from '../../workbench/layout';
import { followSymbols, refreshSymbols } from './symbols';
import { followLabelSets } from './labelSets';
import { followLiveLabels } from './liveLabels';
import { attach, cdp, CdpError, description, followConsole, hasCapability, launch, launchConfigurations, launchProgram, machineCpus, OUTPUT_CHANNEL, paused, refreshModules, status, stop } from './consoleService';
import { GAME_VIEW, renderGameView } from './gameView';
import { BreakpointsView, MemoryMapView, ModulesView, promptBreakpoint, RegistersView } from './debugViews';
import { DISASSEMBLY, FOCUS_ON_BREAK_SETTING, renderDisassembly, revealOnBreak, showDisassembly } from './disassemblyEditor';
import { ACCESS_TRACE, renderAccessTrace, showAccessTrace } from './accessTraceEditor';
import { LABEL_MANAGER, renderLabelManager, showLabelManager } from './labelManager';
import { CHEAT_MANAGER, renderCheatManager, showCheatManager } from './cheatManager';
import { followCheatLists } from './cheatLists';
import { CheatsView } from './cheatsView';
import { CONTROLLER, renderController, showController } from './controllerEditor';
import { MEMORY, renderMemory, showMemory } from './memoryEditor';
import { MEMORY_DIFF, renderMemoryDiff, showMemoryDiff } from './memoryDiffEditor';
import { closeMemoryDump, dumps, openMemoryDump, restoreMemoryDumps } from './memoryDump';
import { renderScanner, SCANNER, showScanner } from './scannerEditor';
import { renderSetup, SETUP, showSetup, type SetupTab } from './setupEditor';
import { activeWorkspace, restoreActiveWorkspace, workspaceConsole } from './consoleWorkspace';
import { createWorkspace, ensureEmulator, saveWorkspaceSetup, startWorkspace } from './workspaceCommands';
import { renderWorkspace, WORKSPACE_EDITOR, workspaceInput } from './workspaceEditor';
import { breakpoints, refreshBreakpoints } from './debugModel';
import { hex } from './cdp';
import { getSetting } from '../../platform/configuration';

function openGameView(): void {
  editors.openEditor({ typeId: GAME_VIEW, resource: 'console-game', title: 'Game', icon: 'device-desktop' });
}

/** The CPU stepping acts on: the one that paused, else the first that can step. */
function stepCpu(): string | undefined {
  const d = description();
  return paused()?.cpu || d?.cpus.find(c => c.capabilities.length === 0 || c.capabilities.includes('execution.step-over'))?.id || d?.cpus[0]?.id;
}

async function guarded(what: string, work: () => Promise<unknown>): Promise<void> {
  try { await work(); }
  catch (err) {
    if (err instanceof CdpError && err.unimplemented) { info(`${what}: the emulator does not support this.`); return; }
    showError(`${what}: ${(err as Error).message}`);
  }
}

function TargetView() {
  const s = status();
  const d = description();
  const p = paused();
  if (s.state === 'idle' || (!d && s.state !== 'launching' && s.state !== 'connected')) {
    return (
      <div className="run-empty">
        {s.error && <p className="run-error"><Codicon name="error" /> {s.error}</p>}
        <p>Start an emulator from a launch configuration, or attach to one that is running.</p>
        {activeWorkspace() && (
          <button className="button" onClick={() => void executeCommand('console.start')}><Codicon name="debug-start" /> Start {activeWorkspace()!.workspace.name}</button>
        )}
        <button className={`button${activeWorkspace() ? ' secondary' : ''}`} onClick={() => void executeCommand('console.startConfiguration')}><Codicon name="debug-start" /> Start Emulator…</button>
        <button className="button secondary" onClick={() => void executeCommand('console.newWorkspace')}><Codicon name="new-file" /> New Console Workspace…</button>
        <button className="button secondary" onClick={() => void executeCommand('console.attach')}>Attach…</button>
      </div>
    );
  }
  if (s.state === 'launching' || !d) {
    return <div className="run-empty"><p><Codicon name="loading" className="codicon-modifier-spin" /> Starting {s.name}…</p></div>;
  }
  const reason = p?.reason.replace(/^PAUSE_REASON_/, '').toLowerCase().replace(/_/g, ' ').replace(/^unspecified$/, '');
  return (
    <div className="run-target">
      <div className={`cd-status ${p ? 'paused' : 'live'}`}>
        <div className="cd-status-head">
          <span className="cd-status-dot" />
          <span className="cd-status-word">{p ? 'Paused' : 'Live'}</span>
          {reason && <span className="cd-status-reason">{reason}</span>}
          <span className="spacer" />
          <button className="action" title="Game" onClick={openGameView}><Codicon name="device-desktop" /></button>
          <button className="action" title="Disassembly" onClick={() => showDisassembly()}><Codicon name="symbol-misc" /></button>
          <button className="action" title="Memory" onClick={() => showMemory()}><Codicon name="database" /></button>
          <button className="action" title="Controller: press buttons in the game, build Joker codes" onClick={() => showController()}><Codicon name="game" /></button>
          <button className="action" title="Snapshots: save memory and the screen, compare, restore, address history" onClick={() => showSnapshotManager()}><Codicon name="device-camera" /></button>
          <button className="action" title="Console Setup: controllers, memory cards, accessories" onClick={() => showSetup()}><Codicon name="settings-gear" /></button>
          <button className="action" title="Emulator output" onClick={() => getChannel(OUTPUT_CHANNEL).show()}><Codicon name="output" /></button>
          <button className="action" title={s.launched ? 'Stop (Shift+F5)' : 'Disconnect (Shift+F5)'} onClick={() => void executeCommand('console.stop')}>
            <Codicon name={s.launched ? 'debug-stop' : 'debug-disconnect'} />
          </button>
        </div>
        <div className="cd-status-buttons">
          {p
            ? <button className="cd-big" title="Continue (F5)" onClick={() => void executeCommand('console.resume')}><Codicon name="debug-continue" /> Resume</button>
            : <button className="cd-big" title="Pause (F6)" onClick={() => void executeCommand('console.pause')}><Codicon name="debug-pause" /> Pause</button>}
          <button className="cd-big" title="Step Over (F10)" disabled={!p} onClick={() => void executeCommand('console.stepOver')}><Codicon name="debug-step-over" /> Over</button>
          <button className="cd-big" title="Step Into (F11)" disabled={!p} onClick={() => void executeCommand('console.stepInto')}><Codicon name="debug-step-into" /> Into</button>
          <button className="cd-big" title="Step Out (Shift+F11)" disabled={!p} onClick={() => void executeCommand('console.stepOut')}><Codicon name="debug-step-out" /> Out</button>
        </div>
      </div>
      <div className="cd-card">
        <div className="cd-card-title"><Codicon name="game" /> {d.game ? 'Loaded game' : d.system.name}</div>
        {d.game ? (() => {
          const known = gameBySerial(d.system.id, d.game.serial);
          const title = d.game.title || known?.title || activeWorkspace()?.workspace.name || d.game.serial;
          const region = d.game.region || known?.region;
          return (
            <div className="cd-game">
              <GameCover console={d.system.id} serial={d.game.serial} title={title} file={d.game.path} className="medium" />
              <div className="cd-game-text">
                <div className="cd-game-title">{title}</div>
                <div className="cd-badges">
                  {d.game.serial && <span className="cd-badge">{d.game.serial}</span>}
                  {region && <span className="cd-badge">{region}</span>}
                  {d.game.sha1 && <span className="muted cd-hash" title={`SHA-1 ${d.game.sha1}`}>{d.game.sha1.slice(0, 8).toUpperCase()}</span>}
                </div>
              </div>
            </div>
          );
        })() : <div className="muted cd-game-none">No game loaded.</div>}
        <div className="muted cd-emulator">{s.hello?.emulator_name} {s.hello?.emulator_version} · {s.address}</div>
      </div>
      <div className="run-section">Memory regions</div>
      <div className="cd-regions">
        {d.spaces.map(sp => {
          // Code opens in Disassembly (as Code Designer's regions did), data in Memory.
          const code = codeViewOf(sp, d.cpus, d.spaces, p?.pcs);
          const cpuName = code ? d.cpus.find(c => c.id === code.cpu)?.name ?? code.cpu : '';
          const about = `${sp.name} · ${sp.id} · ${sp.kind.replace('SPACE_KIND_', '').toLowerCase()}${sp.writable ? '' : ' · read-only'}`;
          return (
            <div key={sp.id} className="cd-region">
              <button className="cd-region-open" onClick={() => (code ? showDisassembly(code.cpu, code.address) : showMemory(sp.id, 0))}
                title={code ? `${about}
Click: Disassembly (${cpuName} at ${hex(code.address)})` : `${about}
Click: Memory`}>
                <Codicon name={code ? 'symbol-misc' : sp.kind === 'SPACE_KIND_CPU_BUS' ? 'symbol-namespace' : 'database'} />
                <span className="cd-region-name">{sp.name}</span>
                <span className="cd-region-size">{formatSize(sp.size)}</span>
              </button>
              {code && (
                <button className="action cd-region-memory" title={`Open ${sp.name} in Memory (bytes)`} onClick={() => showMemory(sp.id, 0)}>
                  <Codicon name="database" />
                </button>
              )}
            </div>
          );
        })}
      </div>
      <div className="run-section">CPUs</div>
      {machineCpus(d.cpus).map(c => (
        <div key={c.id} className="run-row" title={`${c.isa}${c.capabilities.length ? `\n${c.capabilities.join(', ')}` : ''}`}>
          <Codicon name="chip" /> <span>{c.name}</span>
          {p?.pcs[c.id] !== undefined && <code className="run-pc">{hex(p.pcs[c.id])}</code>}
        </div>
      ))}
      <div className="run-section">Devices</div>
      {d.screens.map(sc => <div key={sc.id} className="run-row"><Codicon name="device-desktop" /> <span>{sc.name}</span><span className="muted run-size">{sc.width}×{sc.height}</span></div>)}
      {d.input_ports.map(ip => (
        <div key={ip.id} className="run-row"><Codicon name="game" /> <span>{ip.name}</span>
          <span className="muted run-size">{ip.devices.find(x => x.id === ip.current_device)?.name ?? 'empty'}</span></div>
      ))}
      {d.storage.map(st => (
        <div key={st.id} className="run-row"><Codicon name="save" /> <span>{st.name}</span>
          <span className="muted run-size">{st.current ? st.current.path.split(/[\\/]/).pop() : 'empty'}</span></div>
      ))}
    </div>
  );
}

function formatSize(n: number): string {
  if (n >= 2 ** 30 && n % 2 ** 30 === 0) { return `${n / 2 ** 30} GiB`; }
  if (n >= 2 ** 20) { return `${+(n / 2 ** 20).toFixed(1)} MiB`; }
  if (n >= 1024) { return `${+(n / 1024).toFixed(1)} KiB`; }
  return `${n} B`;
}

export function activateConsole(): void {
  registerConfiguration({
    id: 'console', title: 'General Settings', order: 0, parent: PACKS_SETTINGS_SECTION, properties: {
      'console.launchConfigurations': {
        type: 'array', default: [], order: 1,
        description: 'How emulators are started, as VS Code\'s launch.json: {name, program, args, cwd}. Placeholders: ${config:<setting>}, ${configFlag:<setting>:<flag>} (the flag when a checkbox setting is on), ${pickFile:<title>} (asks for a file), ${workspaceFolder}, and ${portFile}, where the emulator writes the port it debugs on (Ps2Emulator: --debug-server 0 --port-file ${portFile}). An argument left empty drops the flag before it. Until you set your own, the console packs\' launch configurations are used.',
      },
      'console.controllers': {
        type: 'object', default: {}, order: 2,
        description: 'Controller bindings per console and port, as Console Setup > Controllers saves them: {"<console>": {"<port>": {"keyboard": {"KeyX": "cross"}, "gamepad": {"b0": "cross", "a0": "l-stick-x"}}}}. Without one a port uses the defaults: arrows, X/C/Z/S, Q/E, 1/3, Enter and Right Shift on the keyboard, and the standard gamepad layout.',
      },
      [ARCHIVE_SETTING]: {
        type: 'array', items: { type: 'string' }, default: [], order: 3,
        description: 'Folders the Cheat Archive shows: folders of cheat text files (.txt, .cht, CMP and Code Designer cheat files), each subfolder a database, such as the CheatCodeArchive\'s Database folder.',
      },
      [FOCUS_ON_BREAK_SETTING]: {
        type: 'boolean', default: true, order: 5,
        description: 'When a breakpoint, watchpoint, exception or Run to Here stops the emulator, bring Disassembly forward at the program counter of the CPU that stopped, following it.',
      },
      [ARTWORK_FOLDERS_SETTING]: {
        type: 'array', default: [], order: 4,
        items: { type: 'object', properties: {
          console: { type: 'string', title: 'Console', description: 'The console id: nds, ps2, gba…', default: '' },
          folder: { type: 'string', title: 'Folder', description: 'A folder of cover images', default: '' },
        } },
        description: 'Folders of your own box covers, per console, shown ahead of the game database and the pack\'s covers. Images are found by the game\'s name as No-Intro writes it ("Mario Kart DS (USA).jpg", or with the punctuation as dashes, "Mario-Kart-DS--USA-.jpg"), matched against the game file\'s name or its title, or named by serial ("SCUS-97275.png", a DS game code "AMCE.jpg").',
      },
    },
  });

  registerViewContainer({ id: 'run', title: 'Run and Debug', icon: 'debug-alt', location: 'sidebar', order: 3 });
  registerView({
    id: 'console.target', containerId: 'run', order: 0,
    get name() { const d = description(); return d ? d.system.name : 'Emulator'; },
    render: () => <TargetView />,
    actions: [
      { command: 'console.start', icon: 'debug-start', title: 'Start Emulator…' },
      { command: 'console.openGame', icon: 'device-desktop', title: 'Game' },
      { command: 'console.setup', icon: 'settings-gear', title: 'Console Setup' },
      { command: 'console.compatibility', icon: 'checklist', title: 'Game Compatibility' },
      { command: 'console.cheatArchive', icon: 'library', title: 'Cheat Archive' },
      { command: 'debugCommands.show', icon: 'debug-console', title: 'Debug Commands (Bots and Scripts)' },
    ],
  });
  registerView({
    id: 'console.registers', containerId: 'run', name: 'Registers', order: 1,
    render: () => <RegistersView />,
  });
  registerView({
    id: 'console.breakpoints', containerId: 'run', name: 'Breakpoints', order: 2,
    render: () => <BreakpointsView />,
    actions: [
      { command: 'console.addBreakpoint', icon: 'add', title: 'Add Breakpoint…' },
      { command: 'console.removeAllBreakpoints', icon: 'close-all', title: 'Remove All Breakpoints' },
    ],
  });
  registerView({
    id: 'console.memoryMap', containerId: 'run', name: 'Memory Map', order: 3, collapsed: true,
    render: () => <MemoryMapView />,
    actions: [
      { command: 'console.memoryDiff', icon: 'diff', title: 'Memory Diff' },
      { command: 'console.showMemory', icon: 'database', title: 'Memory' },
    ],
  });
  registerView({
    id: 'console.modules', containerId: 'run', name: 'Modules', order: 4, collapsed: true,
    render: () => <ModulesView />,
    actions: [{ command: 'console.refreshModules', icon: 'refresh', title: 'Refresh' }],
  });  registerView({
    id: 'console.cheats', containerId: 'run', name: 'Cheats', order: 5,
    render: () => <CheatsView />,
    actions: [
      { command: 'console.scanner', icon: 'search', title: 'Cheat Scanner' },
      { command: 'console.cheatManager', icon: 'sparkle', title: 'Cheat Manager' },
      { command: 'cheats.convert', icon: 'arrow-swap', title: 'Code Converter' },
      { command: 'console.codePorter', icon: 'repo-forked', title: 'Code Porter' },
      { command: 'console.cheatArchive', icon: 'library', title: 'Cheat Archive' },
    ],
  });

  registerEditorType({ typeId: GAME_VIEW, render: renderGameView });
  registerEditorType({ typeId: DISASSEMBLY, render: renderDisassembly });
  registerEditorType({ typeId: ACCESS_TRACE, render: renderAccessTrace });
  registerEditorType({ typeId: LABEL_MANAGER, render: renderLabelManager });
  registerEditorType({ typeId: CHEAT_MANAGER, render: renderCheatManager });
  registerEditorType({ typeId: CONTROLLER, render: renderController });
  registerEditorType({ typeId: CHEAT_ARCHIVE, render: renderCheatArchive });
  registerEditorType({ typeId: SNAPSHOT_MANAGER, render: renderSnapshotManager });
  registerEditorType({ typeId: CODE_PORTER, render: renderCodePorter });
  registerEditorType({ typeId: COMPATIBILITY, render: renderCompatibility });
  registerEditorType({ typeId: MEMORY, render: renderMemory });
  registerEditorType({ typeId: MEMORY_DIFF, render: renderMemoryDiff });
  registerEditorType({ typeId: SCANNER, render: renderScanner });
  registerEditorType({ typeId: SETUP, render: renderSetup });
  registerEditorType({ typeId: WORKSPACE_EDITOR, render: renderWorkspace });
  registerFileEditor({ id: 'console.workspace', matches: path => workspaceConsole(path) !== undefined, input: workspaceInput });

  registerCommand({
    id: 'console.start', title: 'Start', category: 'Run',
    run: async () => {
      // The open console workspace if there is one, else a launch configuration.
      const ws = activeWorkspace();
      if (!ws) { await executeCommand('console.startConfiguration'); return; }
      updateLayout({ sideBarVisible: true, sideBarContainer: 'run' });
      await guarded('Start', async () => {
        const next = await startWorkspace(ws.path);
        if (next?.state === 'error') { showError(next.error ?? 'The emulator did not start.'); getChannel(OUTPUT_CHANNEL).show(); }
      });
    },
  });
  registerCommand({
    id: 'console.startConfiguration', title: 'Start Emulator from a Launch Configuration…', category: 'Run',
    run: async () => {
      const configs = launchConfigurations();
      if (!configs.length) { info('Add a launch configuration in Settings (Emulators: Launch Configurations).'); return; }
      const picked = configs.length === 1 ? configs[0] : (await showQuickPick(configs.map(c => ({ label: c.name, description: launchProgram(c) || 'not set up yet', detail: c.console ? consoleInfo(c.console)?.name : undefined, data: c })), 'Start which emulator?'))?.data as typeof configs[0] | undefined;
      if (!picked) { return; }
      // A pack's configuration whose program is one of its emulators: set that emulator up first if it is not.
      const emulator = /^\$\{emulator:([\w-]+)\}$/.exec(picked.program)?.[1];
      if (picked.console && emulator && !(await ensureEmulator(picked.console, emulator))) { return; }
      updateLayout({ sideBarVisible: true, sideBarContainer: 'run' });
      await guarded('Start', async () => {
        const next = await launch(picked);
        if (next.state === 'connected') { openGameView(); }
        else if (next.state === 'error') { showError(next.error ?? 'The emulator did not start.'); getChannel(OUTPUT_CHANNEL).show(); }
      });
    },
  });
  registerCommand({
    id: 'console.attach', title: 'Attach to Emulator…', category: 'Run',
    run: async () => {
      const address = await showInputBox({ title: 'Attach to an emulator\'s debug server', value: getSetting<string>('ps2Emulator.debugServer') || '127.0.0.1:28100', placeholder: 'host:port' });
      if (!address) { return; }
      updateLayout({ sideBarVisible: true, sideBarContainer: 'run' });
      await guarded('Attach', async () => {
        const next = await attach(address.trim());
        if (next.state === 'error') { showError(next.error ?? 'Could not attach.'); }
      });
    },
  });
  registerCommand({ id: 'console.labelManager', title: 'Label Manager', category: 'Run', run: () => showLabelManager() });
  registerCommand({ id: 'console.cheatManager', title: 'Cheat Manager', category: 'Run', run: () => showCheatManager() });
  registerCommand({ id: 'console.cheatArchive', title: 'Cheat Archive', category: 'Run', run: () => showCheatArchive() });
  registerCommand({ id: 'console.snapshots', title: 'Snapshot Manager', category: 'Run', run: () => showSnapshotManager() });
  registerCommand({ id: 'console.codePorter', title: 'Code Porter', category: 'Cheats', run: () => showCodePorter() });
  registerCommand({ id: 'console.compatibility', title: 'Game Compatibility', category: 'Run', run: () => showCompatibility() });
  registerCommand({ id: 'console.controller', title: 'Controller', category: 'Run', run: () => showController() });
  registerCommand({ id: 'console.refreshSymbols', title: 'Refresh Symbols', category: 'Run', enabled: () => hasCapability('symbols'), run: () => refreshSymbols() });
  registerCommand({ id: 'console.stop', title: 'Stop Emulator', category: 'Run', enabled: () => status().state !== 'idle', run: () => guarded('Stop', stop) });
  registerCommand({ id: 'console.pause', title: 'Pause', category: 'Run', enabled: () => status().state === 'connected' && !paused(), run: () => guarded('Pause', () => cdp('Execution', 'Pause')) });
  registerCommand({ id: 'console.resume', title: 'Continue', category: 'Run', enabled: () => !!paused(), run: () => guarded('Continue', () => cdp('Execution', 'Resume')) });
  const step = (kind: string, title: string) => () => guarded(title, () => cdp('Execution', 'Step', { cpu: stepCpu(), kind, count: 1 }));
  registerCommand({ id: 'console.stepOver', title: 'Step Over', category: 'Run', enabled: () => !!paused(), run: step('STEP_KIND_OVER', 'Step Over') });
  registerCommand({ id: 'console.stepInto', title: 'Step Into', category: 'Run', enabled: () => !!paused(), run: step('STEP_KIND_INTO', 'Step Into') });
  registerCommand({ id: 'console.stepOut', title: 'Step Out', category: 'Run', enabled: () => !!paused(), run: step('STEP_KIND_OUT', 'Step Out') });
  registerCommand({ id: 'console.openGame', title: 'Show Game', category: 'Run', run: openGameView });
  registerCommand({
    id: 'console.setup', title: 'Console Setup (Controllers, Memory Cards, Accessories)', category: 'Run',
    run: arg => showSetup(typeof arg === 'string' ? arg as SetupTab : undefined),
  });
  registerCommand({ id: 'console.newWorkspace', title: 'New Console Workspace…', category: 'Run', run: (id?: unknown) => createWorkspace(typeof id === 'string' ? id : undefined) });
  registerCommand({
    id: 'console.saveWorkspaceSetup', title: 'Save Current Setup to the Console Workspace', category: 'Run',
    enabled: () => !!activeWorkspace() && status().state === 'connected', run: saveWorkspaceSetup,
  });
  registerCommand({
    id: 'console.openWorkspace', title: 'Open Console Workspace…', category: 'Run',
    run: async () => {
      const path = await showFileDialog({ title: 'Open Console Workspace', key: 'consoleWorkspace', filters: [{ label: 'Console workspaces', extensions: ['cdps2', 'cdn64', 'cdsnes', 'cdnes', 'cdgba', 'cdgbc', 'cdgb', 'cdnds', 'cdps1', 'cdgc'] }] });
      if (path) { editors.openEditor(workspaceInput(path)); }
    },
  });
  registerCommand({ id: 'console.showDisassembly', title: 'Show Disassembly', category: 'Run', run: () => showDisassembly() });
  registerCommand({ id: 'console.showMemory', title: 'Show Memory', category: 'Run', run: () => showMemory() });
  registerCommand({ id: 'console.memoryDiff', title: 'Memory Diff', category: 'Run', run: () => showMemoryDiff() });
  registerCommand({
    id: 'console.openMemoryDump', title: 'Open Memory Dump…', category: 'Run',
    run: async (path?: unknown, base?: unknown) => {
      const file = typeof path === 'string' ? path : await showFileDialog({ title: 'Open a memory dump (EE RAM is 32 MB from 0)', key: 'console.memoryDump', filters: [{ label: 'Memory dumps', extensions: ['bin', 'raw', 'dump', 'mem'] }] });
      if (!file) { return; }
      let at = typeof base === 'number' ? base : undefined;
      if (at === undefined && typeof path !== 'string') {
        const typed = await showInputBox({ title: 'The address of the dump\'s first byte (hex)', value: '0', placeholder: '0 for EE RAM' });
        if (typed === undefined) { return; }
        at = parseInt(typed.replace(/^0x/i, '') || '0', 16) || 0;
      }
      await guarded('Open Memory Dump', () => openMemoryDump(file, at));
    },
  });
  registerCommand({
    id: 'console.closeMemoryDump', title: 'Close Memory Dump…', category: 'Run', enabled: () => dumps().length > 0,
    run: async () => {
      const picked = dumps().length === 1 ? { data: dumps()[0].id } : await showQuickPick(dumps().map(d => ({ label: d.path, data: d.id })), 'Close which dump?');
      if (picked) { closeMemoryDump(picked.data as string); }
    },
  });
  registerCommand({ id: 'console.scanner', title: 'Cheat Scanner', category: 'Run', run: () => showScanner() });
  registerCommand({
    id: 'console.accessTrace', title: 'Trace Memory Accesses', category: 'Run', enabled: () => hasCapability('trace.access'),
    run: () => showAccessTrace(),
  });
  registerCommand({
    id: 'console.refreshModules', title: 'Refresh Modules', category: 'Run', enabled: () => hasCapability('modules'),
    run: () => refreshModules(),
  });
  registerCommand({
    id: 'console.addBreakpoint', title: 'Add Breakpoint…', category: 'Run', enabled: () => status().state === 'connected',
    run: () => promptBreakpoint(prompt => showInputBox({ title: prompt, placeholder: '0x00100000' })),
  });
  registerCommand({
    id: 'console.removeAllBreakpoints', title: 'Remove All Breakpoints', category: 'Run', enabled: () => status().state === 'connected',
    run: async () => {
      for (const b of breakpoints()) { await cdp('Breakpoints', 'Remove', { id: b.id }).catch(() => {}); }
      await refreshBreakpoints();
    },
  });
  registerCommand({
    id: 'console.startOrContinue', title: 'Start or Continue', category: 'Run', hidden: true,
    run: () => executeCommand(paused() ? 'console.resume' : status().state === 'connected' ? 'console.openGame' : 'console.start'),
  });

  registerKeybinding({ key: 'f5', command: 'console.startOrContinue' });
  registerKeybinding({ key: 'shift+f5', command: 'console.stop' });
  registerKeybinding({ key: 'f6', command: 'console.pause' });
  registerKeybinding({ key: 'f10', command: 'console.stepOver' });
  registerKeybinding({ key: 'f11', command: 'console.stepInto' });
  registerKeybinding({ key: 'shift+f11', command: 'console.stepOut' });
  registerKeybinding({ key: 'ctrl+shift+d', command: 'workbench.view.run' });

  registerStatusItem({
    id: 'console.status', alignment: 'left', priority: 80, command: 'workbench.view.run',
    icon: () => (status().state === 'launching' ? 'loading' : paused() ? 'debug-pause' : 'debug-alt'),
    text: () => {
      const s = status();
      const d = description();
      return s.state === 'launching' ? `Starting ${s.name ?? 'emulator'}…` : d ? `${d.system.name}${paused() ? ' (paused)' : ''}` : '';
    },
    tooltip: () => { const s = status(); return `${s.hello?.emulator_name ?? s.name ?? ''} ${s.address ?? ''}`.trim(); },
    prominent: true,
    visible: () => status().state === 'connected' || status().state === 'launching',
  });

  registerStatusItem({
    id: 'console.workspace', alignment: 'left', priority: 79, command: 'console.openActiveWorkspace',
    icon: () => 'game', text: () => activeWorkspace()?.workspace.name ?? '',
    tooltip: () => `Console workspace: ${activeWorkspace()?.path ?? ''}\nF5 starts it`,
    visible: () => !!activeWorkspace() && status().state !== 'connected',
  });
  registerCommand({
    id: 'console.openActiveWorkspace', title: 'Show the Console Workspace', category: 'Run', enabled: () => !!activeWorkspace(),
    run: () => { const ws = activeWorkspace(); if (ws) { editors.openEditor(workspaceInput(ws.path)); } },
  });

  followConsole();
  revealOnBreak(() => getSetting<boolean>(FOCUS_ON_BREAK_SETTING) !== false);
  void restoreMemoryDumps();
  followSymbols();
  followLabelSets();
  followCheatLists();
  followLiveLabels();
  void restoreActiveWorkspace();
}
