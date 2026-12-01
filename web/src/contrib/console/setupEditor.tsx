// Console Setup: the controller, storage, accessory and settings screens, for whatever console is attached.
// Each tab is drawn from the target's description (Describe: input ports and devices, storage slots, expansion
// slots, the settings schema), so it fits every console and every emulator.

import { useEffect, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { signal } from '../../base/signals';
import { getSetting } from '../../platform/configuration';
import { controllerArt, type ControllerArt } from '../../platform/consoles';
import { fileEditorFor } from '../../platform/contributions';
import { showFileDialog } from '../../platform/fileDialog';
import { showQuickPick } from '../../platform/quickInput';
import { error as showError, info } from '../../platform/notifications';
import * as editors from '../../workbench/editorService';
import { CdpError, cdp, description, refreshDescription, status } from './consoleService';
import {
  bindingsFor, controlValues, currentDevice, gamepadInputName, inputFor, isAxis, keyName, readGamepad, rebind,
  saveBindings, unbind, type PortBindings,
} from './inputMap';
import type { ExpansionSlot, InputDevice, InputPort, StorageSlot } from './cdp';
import { activeWorkspace } from './consoleWorkspace';

export const SETUP = 'console.setup';
export type SetupTab = 'controllers' | 'storage' | 'accessories' | 'settings';
const setupTab = signal<SetupTab>('controllers');

export function showSetup(tab?: SetupTab): void {
  if (tab) { setupTab.set(tab); }
  editors.openEditor({ typeId: SETUP, resource: 'console-setup', title: 'Console Setup', icon: 'settings-gear' });
}

async function run(what: string, work: () => Promise<unknown>): Promise<boolean> {
  try { await work(); return true; }
  catch (err) {
    showError(`${what}: ${err instanceof CdpError && err.unimplemented ? 'the emulator does not support this' : (err as Error).message}`);
    return false;
  }
}

// ------------------------------------------------------------------ controllers

type Capture = { control: string; kind: 'keyboard' | 'gamepad' } | null;

/**
 * The controller's picture from its console's pack: a dot on each control that lights up while it is pressed;
 * clicking one binds it to the next key. Sticks show where they are pushed.
 */
function ControllerPicture({ art, device, bindings, live, capture, onPick }: {
  art: ControllerArt; device: InputDevice; bindings: PortBindings; live: Record<string, number>; capture: Capture;
  onPick: (control: string) => void;
}) {
  const control = (id: string) => device.controls.find(c => c.id === id);
  const describe = (id: string) => {
    const c = control(id);
    const key = inputFor(bindings.keyboard, id);
    const pad = inputFor(bindings.gamepad, id);
    return `${c?.name ?? id}: ${key ? keyName(key) : 'no key'}, ${pad ? gamepadInputName(pad) : 'no gamepad input'}. Click to bind a key.`;
  };
  return (
    <div className="setup-picture" style={{ aspectRatio: `${art.width} / ${art.height}` }}>
      <img src={art.image} alt={`${device.name}`} draggable={false} />
      {(art.sticks ?? []).filter(st => control(st.x) && control(st.y)).map(st => {
        const axis = (id: string) => {
          const c = control(id)!;
          const centre = (c.min + c.max) / 2;
          return Math.max(-1, Math.min(1, ((live[id] ?? centre) - centre) / ((c.max - c.min) / 2)));
        };
        const dx = axis(st.x) * st.radius * 0.6;
        const dy = axis(st.y) * st.radius * 0.6 * (art.width / art.height);
        const pressed = st.press ? (live[st.press] ?? 0) > 0 : false;
        const moved = Math.abs(dx) + Math.abs(dy) > st.radius * 0.05;
        return (
          <button key={st.x} className={`setup-stick${moved || pressed ? ' active' : ''}${st.press && capture?.control === st.press ? ' capturing' : ''}`}
            style={{ left: `${st.at[0] + dx}%`, top: `${st.at[1] + dy}%`, width: `${st.radius}%` }}
            title={`${control(st.x)!.name} / ${control(st.y)!.name}${st.press ? `. ${describe(st.press)}` : ''}`}
            onClick={() => { if (st.press && control(st.press)) { onPick(st.press); } }} />
        );
      })}
      {Object.entries(art.buttons).filter(([id]) => control(id)).map(([id, [x, y]]) => {
        const bound = !!(inputFor(bindings.keyboard, id) || inputFor(bindings.gamepad, id));
        return (
          <button key={id} className={`setup-spot${(live[id] ?? 0) > 0 ? ' active' : ''}${capture?.control === id ? ' capturing' : ''}${bound ? '' : ' unbound'}`}
            style={{ left: `${x}%`, top: `${y}%` }} title={describe(id)} aria-label={control(id)!.name} onClick={() => onPick(id)} />
        );
      })}
    </div>
  );
}

function Controllers() {
  const d = description()!;
  const [portId, setPortId] = useState(d.input_ports[0]?.id ?? '');
  const port: InputPort | undefined = d.input_ports.find(p => p.id === portId) ?? d.input_ports[0];
  const device = currentDevice(port);
  const [bindings, setBindings] = useState<PortBindings>(() => bindingsFor(d.system.id, port));
  const [capture, setCapture] = useState<Capture>(null);
  const [live, setLive] = useState<Record<string, number>>({});
  const keys = useRef(new Set<string>());
  const padIndex = Math.max(0, d.input_ports.findIndex(p => p.id === port?.id));

  // Settings load after the workbench starts, and another window may change them: follow the setting.
  const savedText = JSON.stringify([getSetting<unknown>('console.controllers') ?? {}, activeWorkspace()?.workspace.controllers ?? null]);
  useEffect(() => { setBindings(bindingsFor(d.system.id, port)); setCapture(null); }, [port?.id, port?.current_device, d.system.id, savedText]);

  const save = (next: PortBindings) => {
    setBindings(next);
    if (port) { void saveBindings(d.system.id, port.id, next); }
  };

  /** The live test's values now: held keys, and the gamepad as last read. */
  const showLive = () => {
    const pad = (navigator.getGamepads?.() ?? [])[padIndex] ?? null;
    if (device) { setLive(controlValues(device, bindings, keys.current, pad ? readGamepad(pad) : null)); }
  };

  // Keys: a capture binds the next key; otherwise keys light up the live test at once (not on the next
  // animation frame, which a hidden page never gets).
  useEffect(() => {
    const down = (e: KeyboardEvent) => {
      // Typing in a field is not a binding (the target may also be the window, which is no element).
      if (e.target instanceof Element && e.target.closest('input, select, textarea')) { return; }
      if (capture?.kind === 'keyboard') {
        e.preventDefault();
        e.stopPropagation();
        if (e.code === 'Escape') { setCapture(null); return; }
        save(e.code === 'Delete' || e.code === 'Backspace' ? unbind(bindings, capture.control) : rebind(bindings, 'keyboard', e.code, capture.control));
        setCapture(null);
        return;
      }
      keys.current.add(e.code);
      showLive();
    };
    const up = (e: KeyboardEvent) => { keys.current.delete(e.code); showLive(); };
    window.addEventListener('keydown', down, true);
    window.addEventListener('keyup', up, true);
    return () => { window.removeEventListener('keydown', down, true); window.removeEventListener('keyup', up, true); };
  }, [capture, bindings]);

  // Gamepad: a capture binds the first button pressed or stick moved; the live test shows the rest.
  useEffect(() => {
    let frame = 0;
    let baseline: ReturnType<typeof readGamepad> | null = null;
    const poll = () => {
      const pad = (navigator.getGamepads?.() ?? [])[padIndex] ?? null;
      const state = pad ? readGamepad(pad) : null;
      if (capture?.kind === 'gamepad' && state && device) {
        baseline ??= state;
        const control = device.controls.find(c => c.id === capture.control);
        const button = [...state.buttons].find(b => !baseline!.buttons.has(b));
        const axis = state.axes.findIndex((v, i) => Math.abs(v) > 0.6 && Math.abs(baseline!.axes[i] ?? 0) < 0.3);
        if (button !== undefined) { save(rebind(bindings, 'gamepad', `b${button}`, capture.control)); setCapture(null); }
        else if (axis >= 0 && control) {
          const input = isAxis(control) ? `a${axis}` : `a${axis}${state.axes[axis] > 0 ? '+' : '-'}`;
          save(rebind(bindings, 'gamepad', input, capture.control));
          setCapture(null);
        }
      }
      if (device) { setLive(controlValues(device, bindings, keys.current, state)); }
      frame = requestAnimationFrame(poll);
    };
    frame = requestAnimationFrame(poll);
    return () => cancelAnimationFrame(frame);
  }, [capture, bindings, device, padIndex]);

  if (!port || !device) { return <p className="setup-empty">This console describes no controller ports.</p>; }
  const pad = (navigator.getGamepads?.() ?? [])[padIndex];
  const art = controllerArt(d.system.id, device.id);

  return (
    <div>
      <div className="setup-ports" role="tablist">
        {d.input_ports.map(p => (
          <button key={p.id} role="tab" aria-selected={p.id === port.id} className={`custom-tab${p.id === port.id ? ' active' : ''}`} onClick={() => setPortId(p.id)}>
            <Codicon name="game" /> {p.name}
          </button>
        ))}
      </div>
      <div className="setup-row">
        <label>Device</label>
        <select className="select" value={port.current_device} disabled={port.devices.length < 2}
          onChange={e => void run('Device', async () => { await cdp('Input', 'SetDevice', { port: port.id, device: e.target.value }); await refreshDescription(); })}>
          {port.devices.map(dv => <option key={dv.id} value={dv.id}>{dv.name}</option>)}
        </select>
        <span className="muted">{pad ? `Gamepad ${padIndex + 1}: ${pad.id.replace(/\s*\(.*\)$/, '')}` : `Gamepad ${padIndex + 1} not connected (press a button on it)`}</span>
        <span className="spacer" />
        <button className="button secondary" onClick={() => { if (port) { void saveBindings(d.system.id, port.id, null); setBindings(bindingsFor(d.system.id, { ...port })); info('Defaults restored.'); } }}>Reset to Defaults</button>
      </div>
      {art && <ControllerPicture art={art} device={device} bindings={bindings} live={live} capture={capture}
        onPick={control => setCapture({ control, kind: 'keyboard' })} />}
      <table className="setup-table">
        <thead><tr><th>Control</th><th>Keyboard</th><th>Gamepad</th><th>Live</th></tr></thead>
        <tbody>
          {device.controls.map(c => {
            const key = inputFor(bindings.keyboard, c.id);
            const input = inputFor(bindings.gamepad, c.id);
            const capturing = capture?.control === c.id;
            const value = live[c.id] ?? 0;
            const centre = isAxis(c) && c.kind !== 'INPUT_CONTROL_KIND_TRIGGER' ? (c.min + c.max) / 2 : c.min;
            const active = isAxis(c) ? Math.abs(value - centre) > (c.max - c.min) * 0.05 : value > 0;
            return (
              <tr key={c.id} className={active ? 'active' : ''}>
                <td>{c.name} <span className="muted">{isAxis(c) ? `${c.min}–${c.max}` : ''}</span></td>
                <td>
                  <button className={`setup-bind${capturing && capture?.kind === 'keyboard' ? ' capturing' : ''}`} title="Click, then press a key (Delete clears, Escape cancels)"
                    onClick={() => setCapture({ control: c.id, kind: 'keyboard' })}>
                    {capturing && capture?.kind === 'keyboard' ? 'Press a key…' : key ? keyName(key) : '—'}
                  </button>
                </td>
                <td>
                  <button className={`setup-bind${capturing && capture?.kind === 'gamepad' ? ' capturing' : ''}`} title="Click, then press a button or move a stick on the gamepad"
                    onClick={() => setCapture({ control: c.id, kind: 'gamepad' })}>
                    {capturing && capture?.kind === 'gamepad' ? 'Press a button or move a stick…' : input ? gamepadInputName(input) : '—'}
                  </button>
                </td>
                <td>
                  {isAxis(c)
                    ? <div className="usage-meter setup-axis"><div style={{ width: `${((value - c.min) / Math.max(1, c.max - c.min)) * 100}%` }} /></div>
                    : <span className={`setup-led${active ? ' on' : ''}`} />}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
      <p className="muted setup-note">{activeWorkspace()?.workspace.console === d.system.id ? `Bindings are saved in the console workspace ${activeWorkspace()!.workspace.name}.` : 'Bindings are kept per console and port.'} Press keys or gamepad buttons here to test them; in the Game view the keyboard plays the first port while the game has focus.</p>
    </div>
  );
}

// ------------------------------------------------------------------ storage

function sizeLabel(n: number): string {
  return n >= 2 ** 30 ? `${+(n / 2 ** 30).toFixed(1)} GB` : `${+(n / 2 ** 20).toFixed(1)} MB`;
}

function StorageTab() {
  const d = description()!;
  const slots = d.storage;
  if (!slots.length) {
    return <p className="setup-empty">This emulator reports no memory cards, hard disks or other save media.</p>;
  }
  const after = () => refreshDescription();
  /** A format kept as a folder rather than a file (PCSX2's folder memory cards). */
  const folderFormat = (slot: StorageSlot) => slot.formats.find(f => f.extensions.length === 0 && f.id === 'folder');
  const fileFilters = (slot: StorageSlot) => {
    const exts = [...new Set(slot.formats.flatMap(f => f.extensions.map(e => e.replace(/^\./, ''))))];
    return exts.length ? [{ label: slot.formats.map(f => f.name).join(', '), extensions: exts }] : undefined;
  };
  return (
    <div className="setup-cards">
      {slots.map(slot => (
        <section key={slot.id} className="account-card">
          <header>
            <Codicon name={slot.kind === 'STORAGE_KIND_HARD_DISK' ? 'server' : 'save'} />
            <h2>{slot.name}</h2>
            <span className="muted">{slot.hot_swap ? 'can be swapped while playing' : 'swap while stopped'}</span>
          </header>
          <p>{slot.current ? <><Codicon name={slot.formats.find(f => f.id === slot.current!.format)?.extensions.length === 0 ? 'folder' : 'file'} /> <code>{slot.current.path || '(a card without a file)'}</code> <span className="muted">· {sizeLabel(slot.current.size)}</span></> : <span className="muted">Empty</span>}</p>
          <div className="account-buttons">
            <button className="button" onClick={async () => {
              const format = slot.formats.find(f => f.extensions.length) ?? slot.formats[0];
              // Media made in several sizes (hard disks) ask which; sparse images take room only as written.
              let size = format?.sizes[0] ?? 0;
              if ((format?.sizes.length ?? 0) > 1) {
                const picked = await showQuickPick(format!.sizes.map((n, i) => ({ label: sizeLabel(n), description: i === 0 ? 'default' : undefined, data: n })), `Size of the new ${format!.name}`);
                if (!picked) { return; }
                size = picked.data as number;
              }
              const path = await showFileDialog({ title: `New ${format?.name ?? 'medium'}`, save: true, filters: fileFilters(slot), key: `storage:${slot.kind}` });
              if (path && await run('New', () => cdp('Storage', 'Create', { slot: slot.id, format: format?.id ?? '', size, path, insert: true }))) { await after(); }
            }}><Codicon name="new-file" /> New…</button>
            <button className="button secondary" onClick={async () => {
              const path = await showFileDialog({ title: `Insert into ${slot.name}`, filters: fileFilters(slot), key: `storage:${slot.kind}` });
              if (path && await run('Insert', () => cdp('Storage', 'Insert', { slot: slot.id, path }))) { await after(); }
            }}><Codicon name="folder-opened" /> Insert…</button>
            {folderFormat(slot) && (
              <>
                <button className="button secondary" title={`A folder of saves (${folderFormat(slot)!.name})`} onClick={async () => {
                  const format = folderFormat(slot)!;
                  const path = await showFileDialog({ title: `New ${format.name}: name the folder`, save: true, key: `storage:${slot.kind}:folder` });
                  if (path && await run('New Folder', () => cdp('Storage', 'Create', { slot: slot.id, format: format.id, size: format.sizes[0] ?? 0, path, insert: true }))) { await after(); }
                }}><Codicon name="new-folder" /> New Folder…</button>
                <button className="button secondary" onClick={async () => {
                  const path = await showFileDialog({ title: `Insert a folder into ${slot.name}`, folders: true, key: `storage:${slot.kind}:folder` });
                  if (path && await run('Insert', () => cdp('Storage', 'Insert', { slot: slot.id, path, format: folderFormat(slot)!.id }))) { await after(); }
                }}><Codicon name="folder" /> Insert Folder…</button>
              </>
            )}
            <button className="button secondary" disabled={!slot.current} onClick={async () => { if (await run('Eject', () => cdp('Storage', 'Eject', { slot: slot.id }))) { await after(); } }}>
              <Codicon name="debug-disconnect" /> Eject
            </button>
            <button className="button secondary" disabled={!slot.current} title="Write the card to its file now" onClick={() => void run('Save', async () => { await cdp('Storage', 'Flush', { slot: slot.id }); info(`${slot.name} saved.`); })}>
              <Codicon name="save" /> Save Now
            </button>
            {slot.current?.path && fileEditorFor(slot.current.path) && (
              <button className="button secondary" title="See what is on it (saved first)" onClick={() => void run('Browse', async () => {
                await cdp('Storage', 'Flush', { slot: slot.id });
                editors.openEditor(fileEditorFor(slot.current!.path)!.input(slot.current!.path));
              })}><Codicon name="list-tree" /> Browse</button>
            )}
          </div>
        </section>
      ))}
      <p className="muted setup-note">Ejecting or swapping saves the card to its own file first; stopping the emulator from Studio saves every card.</p>
    </div>
  );
}

// ------------------------------------------------------------------ accessories

function AccessoriesTab() {
  const d = description()!;
  const slots: ExpansionSlot[] = d.expansions;
  if (!slots.length) {
    return <p className="setup-empty">This emulator reports no expansion slots or accessories (expansion paks, controller paks, add-ons).</p>;
  }
  return (
    <div className="setup-cards">
      {slots.map(slot => {
        const current = slot.options.find(o => o.id === slot.current);
        return (
          <section key={slot.id} className="account-card">
            <header><Codicon name="extensions" /><h2>{slot.name}</h2><span className="muted">{slot.location === 'console' ? 'on the console' : slot.location}</span></header>
            <div className="setup-row">
              <select className="select" value={slot.current} onChange={async e => {
                const option = slot.options.find(o => o.id === e.target.value);
                const reply = await cdp<{ pending_reset: boolean }>('Expansions', 'Set', { slot: slot.id, option: e.target.value }).catch(err => { showError((err as Error).message); return null; });
                if (reply?.pending_reset) { info(`${option?.name ?? 'The change'} takes effect at the next reset.`); }
                await refreshDescription();
              }}>
                {slot.options.map(o => <option key={o.id} value={o.id}>{o.name}{o.requires_reset ? ' (needs a reset)' : ''}</option>)}
              </select>
              {current?.description && <span className="muted">{current.description}</span>}
            </div>
          </section>
        );
      })}
    </div>
  );
}

// ------------------------------------------------------------------ settings

interface SchemaProperty {
  type?: string;
  enum?: unknown[];
  'x-cdp-labels'?: string[];
  'x-cdp-group'?: string;
  'x-cdp-restart'?: boolean;
  description?: string;
  title?: string;
  minimum?: number;
  maximum?: number;
  default?: unknown;
}

function SettingsTab() {
  const [schema, setSchema] = useState<{ properties?: Record<string, SchemaProperty> } | null>(null);
  const [values, setValues] = useState<Record<string, unknown>>({});
  const [problem, setProblem] = useState<string | null>(null);
  const load = async () => {
    try {
      const reply = await cdp<{ schema_json: string; values_json: Record<string, string> }>('Settings', 'Get', {});
      setSchema(JSON.parse(reply.schema_json || '{}'));
      setValues(Object.fromEntries(Object.entries(reply.values_json).map(([k, v]) => [k, JSON.parse(v)])));
    } catch (err) {
      setProblem(err instanceof CdpError && err.unimplemented ? null : (err as Error).message);
      setSchema({});
    }
  };
  useEffect(() => { void load(); }, []);
  if (!schema) { return <div className="editor-loading" />; }
  const props = Object.entries(schema.properties ?? {});
  if (!props.length) {
    return <p className="setup-empty">{problem ?? 'This emulator has no settings to change from Studio. Its launch configuration sets how it starts.'}</p>;
  }
  const set = async (key: string, value: unknown) => {
    setValues(v => ({ ...v, [key]: value }));
    const reply = await cdp<{ needs_restart: string[]; errors: Record<string, string> }>('Settings', 'Set', { values_json: { [key]: JSON.stringify(value) } })
      .catch(err => { showError((err as Error).message); return null; });
    if (reply?.errors[key]) { showError(`${key}: ${reply.errors[key]}`); void load(); }
    else if (reply?.needs_restart.includes(key)) { info('This takes effect when the game restarts.'); }
  };
  const groups = new Map<string, Array<[string, SchemaProperty]>>();
  for (const entry of props) {
    const g = entry[1]['x-cdp-group'] ?? 'General';
    if (!groups.has(g)) { groups.set(g, []); }
    groups.get(g)!.push(entry);
  }
  return (
    <div className="setup-cards">
      {[...groups].map(([group, entries]) => (
        <section key={group} className="account-card">
          <header><h2>{group}</h2></header>
          {entries.map(([key, p]) => {
            const value = values[key] ?? p.default;
            return (
              <div key={key} className="setup-setting">
                <div className="setup-setting-label">{p.title ?? key}{p['x-cdp-restart'] && <span className="muted"> · restart</span>}</div>
                {p.description && <div className="muted setup-setting-description">{p.description}</div>}
                {p.type === 'boolean' ? (
                  <input type="checkbox" checked={!!value} onChange={e => void set(key, e.target.checked)} />
                ) : p.enum ? (
                  <select className="select" value={String(value)} onChange={e => void set(key, p.enum!.find(x => String(x) === e.target.value))}>
                    {p.enum.map((x, i) => <option key={String(x)} value={String(x)}>{p['x-cdp-labels']?.[i] ?? String(x)}</option>)}
                  </select>
                ) : p.type === 'number' || p.type === 'integer' ? (
                  <input className="input" type="number" min={p.minimum} max={p.maximum} defaultValue={value as number}
                    onBlur={e => void set(key, Number(e.target.value))} />
                ) : (
                  <input className="input" defaultValue={String(value ?? '')} onBlur={e => void set(key, e.target.value)} />
                )}
              </div>
            );
          })}
        </section>
      ))}
    </div>
  );
}

// ------------------------------------------------------------------ the editor

const TABS: Array<{ id: SetupTab; title: string; icon: string }> = [
  { id: 'controllers', title: 'Controllers', icon: 'game' },
  { id: 'storage', title: 'Memory Cards & Storage', icon: 'save' },
  { id: 'accessories', title: 'Accessories', icon: 'extensions' },
  { id: 'settings', title: 'Settings', icon: 'settings' },
];

function Setup() {
  const d = description();
  const tab = setupTab();
  if (status().state !== 'connected' || !d) {
    return <div className="editor-message">Start or attach an emulator to set up its console.</div>;
  }
  return (
    <div className="accounts">
      <div className="accounts-inner wide">
        <div className="mcp-title"><h1>{d.system.name}</h1><span className="muted">{status().hello?.emulator_name}</span></div>
        <div className="custom-tabs" role="tablist">
          {TABS.map(t => (
            <button key={t.id} role="tab" aria-selected={tab === t.id} className={`custom-tab${tab === t.id ? ' active' : ''}`} onClick={() => setupTab.set(t.id)}>
              <Codicon name={t.icon} /> {t.title}
              {t.id === 'storage' && d.storage.length > 0 && <span className="muted"> {d.storage.length}</span>}
              {t.id === 'accessories' && d.expansions.length > 0 && <span className="muted"> {d.expansions.length}</span>}
            </button>
          ))}
        </div>
        {tab === 'controllers' && <Controllers />}
        {tab === 'storage' && <StorageTab />}
        {tab === 'accessories' && <AccessoriesTab />}
        {tab === 'settings' && <SettingsTab />}
      </div>
    </div>
  );
}

export function renderSetup() {
  return <Setup />;
}
