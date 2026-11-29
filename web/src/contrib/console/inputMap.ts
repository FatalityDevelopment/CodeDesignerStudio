// How the keyboard and gamepads drive a console's controller ports. Bindings are kept per console and port in
// the `console.controllers` setting; without one, defaults map by control id, so they fit every pad (X is the
// PlayStation's cross and Nintendo's A). Gamepads use the browser's standard layout; gamepad n drives port n+1.

import { getSetting, updateSetting } from '../../platform/configuration';
import type { InputControl, InputDevice, InputPort } from './cdp';
import { activeWorkspace, writeWorkspace } from './consoleWorkspace';

/** A port's bindings: keyboard codes and gamepad inputs ("b0" buttons, "a1+" / "a1-" axis halves, "a0" whole axes) to control ids. */
export interface PortBindings {
  keyboard: Record<string, string>;
  gamepad: Record<string, string>;
}

/** Keys to candidate control ids: the first id the device has is bound. */
export const DEFAULT_KEYS: Record<string, string[]> = {
  ArrowUp: ['up', 'dpad-up'],
  ArrowDown: ['down', 'dpad-down'],
  ArrowLeft: ['left', 'dpad-left'],
  ArrowRight: ['right', 'dpad-right'],
  KeyX: ['cross', 'a'],
  KeyC: ['circle', 'b'],
  KeyZ: ['square', 'y'],
  KeyS: ['triangle', 'x'],
  KeyQ: ['l1', 'l'],
  KeyE: ['r1', 'r'],
  Digit1: ['l2', 'zl', 'z'],
  Digit3: ['r2', 'zr'],
  Enter: ['start'],
  ShiftRight: ['select'],
  Backspace: ['select'],
  KeyA: ['l3'],
  KeyD: ['r3'],
};

/** The standard gamepad layout's buttons and sticks to candidate control ids. */
export const DEFAULT_GAMEPAD: Record<string, string[]> = {
  b0: ['cross', 'a'],
  b1: ['circle', 'b'],
  b2: ['square', 'y'],
  b3: ['triangle', 'x'],
  b4: ['l1', 'l'],
  b5: ['r1', 'r'],
  b6: ['l2', 'zl', 'z'],
  b7: ['r2', 'zr'],
  b8: ['select'],
  b9: ['start'],
  b10: ['l3'],
  b11: ['r3'],
  b12: ['up', 'dpad-up'],
  b13: ['down', 'dpad-down'],
  b14: ['left', 'dpad-left'],
  b15: ['right', 'dpad-right'],
  a0: ['l-stick-x', 'stick-x'],
  a1: ['l-stick-y', 'stick-y'],
  a2: ['r-stick-x', 'c-stick-x'],
  a3: ['r-stick-y', 'c-stick-y'],
};

export function currentDevice(port: InputPort | undefined): InputDevice | undefined {
  return port?.devices.find(d => d.id === port.current_device);
}

/** Defaults resolved against a device: each input bound to the first candidate the device has. */
export function defaultBindings(device: InputDevice | undefined): PortBindings {
  const has = (id: string, axis: boolean) => device?.controls.some(c => c.id === id && (axis ? isAxis(c) : !isAxis(c))) ?? false;
  const pick = (table: Record<string, string[]>, axisInputs: boolean) => {
    const out: Record<string, string> = {};
    for (const [input, ids] of Object.entries(table)) {
      const axis = axisInputs && input.startsWith('a');
      const id = ids.find(x => has(x, axis));
      if (id) { out[input] = id; }
    }
    return out;
  };
  return { keyboard: pick(DEFAULT_KEYS, false), gamepad: pick(DEFAULT_GAMEPAD, true) };
}

export function isAxis(control: InputControl): boolean {
  return control.kind === 'INPUT_CONTROL_KIND_AXIS' || control.kind === 'INPUT_CONTROL_KIND_TRIGGER';
}

type AllBindings = Record<string, Record<string, Partial<PortBindings>>>;

/** A port's bindings: what was saved for this console and port, else the defaults for its device. */
/** The open console workspace's bindings for this console, which take the place of the settings'. */
function workspaceBindings(system: string): Record<string, PortBindings> | undefined {
  const active = activeWorkspace();
  return active?.workspace.console === system ? active.workspace.controllers ?? {} : undefined;
}

/**
 * A port's bindings: the open console workspace's for this console, else what the settings saved for it, else
 * the defaults for its device.
 */
export function bindingsFor(system: string, port: InputPort | undefined): PortBindings {
  const fromWorkspace = workspaceBindings(system);
  const saved = fromWorkspace
    ? fromWorkspace[port?.id ?? '']
    : (getSetting<AllBindings>('console.controllers') ?? {})[system]?.[port?.id ?? ''];
  const defaults = defaultBindings(currentDevice(port));
  return {
    keyboard: saved?.keyboard ?? defaults.keyboard,
    gamepad: saved?.gamepad ?? defaults.gamepad,
  };
}

/** Saves a port's bindings: into the open console workspace when it is this console's, else the settings. */
export async function saveBindings(system: string, port: string, bindings: PortBindings | null): Promise<void> {
  const active = activeWorkspace();
  if (active?.workspace.console === system) {
    const controllers = { ...(active.workspace.controllers ?? {}) };
    if (bindings) { controllers[port] = bindings; } else { delete controllers[port]; }
    await writeWorkspace(active.path, { ...active.workspace, controllers });
    return;
  }
  const all: AllBindings = structuredClone(getSetting<AllBindings>('console.controllers') ?? {});
  const forSystem = { ...(all[system] ?? {}) };
  if (bindings) { forSystem[port] = bindings; } else { delete forSystem[port]; }
  if (Object.keys(forSystem).length) { all[system] = forSystem; } else { delete all[system]; }
  await updateSetting('console.controllers', all);
}

/** The bindings with one input bound to `control` (taking it off any other input of the same kind). */
export function rebind(bindings: PortBindings, kind: 'keyboard' | 'gamepad', input: string, control: string): PortBindings {
  const table = Object.fromEntries(Object.entries(bindings[kind]).filter(([, c]) => c !== control));
  table[input] = control;
  return { ...bindings, [kind]: table };
}

export function unbind(bindings: PortBindings, control: string): PortBindings {
  const strip = (t: Record<string, string>) => Object.fromEntries(Object.entries(t).filter(([, c]) => c !== control));
  return { keyboard: strip(bindings.keyboard), gamepad: strip(bindings.gamepad) };
}

/** The input bound to a control, for showing. */
export function inputFor(table: Record<string, string>, control: string): string | undefined {
  return Object.entries(table).find(([, c]) => c === control)?.[0];
}

/** A gamepad input's name for people: "Button 0", "Axis 1 +". */
export function gamepadInputName(input: string): string {
  const m = /^([ab])(\d+)([+-]?)$/.exec(input);
  if (!m) { return input; }
  return m[1] === 'b' ? `Button ${m[2]}` : `Axis ${m[2]}${m[3] ? ` ${m[3]}` : ''}`;
}

/** A keyboard code's name for people: "KeyX" → "X", "ArrowUp" → "↑". */
export function keyName(code: string): string {
  const arrows: Record<string, string> = { ArrowUp: '↑', ArrowDown: '↓', ArrowLeft: '←', ArrowRight: '→' };
  return arrows[code] ?? code.replace(/^Key/, '').replace(/^Digit/, '').replace(/(Left|Right)$/, ' $1');
}

const DEAD_ZONE = 0.2;

/** A gamepad's state as the inputs PortBindings names: pressed buttons, and axis values -1..1. */
export interface PadState { buttons: Set<number>; axes: number[] }

export function readGamepad(pad: Gamepad): PadState {
  return {
    buttons: new Set(pad.buttons.flatMap((b, i) => (b.pressed || b.value > 0.5 ? [i] : []))),
    axes: pad.axes.map(v => (Math.abs(v) < DEAD_ZONE ? 0 : v)),
  };
}

/**
 * The control values a port's device gets from held keys and a gamepad: buttons 0 or 1, axes scaled into the
 * control's range (centre when untouched). Every control of the device is included, so a state replaces the last.
 */
export function controlValues(device: InputDevice, bindings: PortBindings, keys: Set<string>, pad: PadState | null): Record<string, number> {
  const values: Record<string, number> = {};
  for (const c of device.controls) {
    // The rest position: the middle of the range, rounded down (a DualShock 2's stick rests at 127 of 0-255).
    if (isAxis(c)) { values[c.id] = c.kind === 'INPUT_CONTROL_KIND_TRIGGER' ? c.min : Math.floor((c.min + c.max) / 2); }
    else if (c.kind === 'INPUT_CONTROL_KIND_BUTTON') { values[c.id] = 0; }
  }
  for (const [code, id] of Object.entries(bindings.keyboard)) {
    if (keys.has(code) && id in values) {
      const control = device.controls.find(c => c.id === id)!;
      values[id] = isAxis(control) ? control.max : 1;
    }
  }
  if (pad) {
    for (const [input, id] of Object.entries(bindings.gamepad)) {
      const control = device.controls.find(c => c.id === id);
      if (!control) { continue; }
      const m = /^([ab])(\d+)([+-]?)$/.exec(input);
      if (!m) { continue; }
      const n = Number(m[2]);
      if (m[1] === 'b') {
        if (pad.buttons.has(n)) { values[id] = isAxis(control) ? control.max : 1; }
      } else {
        const v = pad.axes[n] ?? 0;
        if (m[3] === '+' || m[3] === '-') {
          const half = m[3] === '+' ? Math.max(0, v) : Math.max(0, -v);
          if (half > 0) { values[id] = isAxis(control) ? control.min + half * (control.max - control.min) : 1; }
        } else if (isAxis(control)) {
          values[id] = Math.round(control.min + ((v + 1) / 2) * (control.max - control.min));
        }
      }
    }
  }
  return values;
}
