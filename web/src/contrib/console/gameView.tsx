// The game view: the target's screen, streamed (server/src/console: /api/console/frames), with the keyboard as
// the first controller while the view has focus. Works for every emulator, since every CDP server streams
// frames and describes its screens and controls.

import { useEffect, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { executeCommand } from '../../platform/commands';
import { getSetting } from '../../platform/configuration';
import { cdp, description, hasCapability, paused, sendInput, status } from './consoleService';
import type { InputPort } from './cdp';

export const GAME_VIEW = 'console.game';

/** Width, height and frame number (u32 each) before the RGBA bytes; see server/src/console/routes.ts. */
const HEADER = 12;

/**
 * Keys (KeyboardEvent.code) to control ids. A key names several ids so one map serves every pad: the first
 * id the port's device has is used (X is the PlayStation's cross and Nintendo's A).
 */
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

/** The key map: the defaults, overridden by `console.keyboard` (code to control id, or a list of ids). */
export function keyMap(): Record<string, string[]> {
  const custom = getSetting<Record<string, unknown>>('console.keyboard') ?? {};
  const map: Record<string, string[]> = { ...DEFAULT_KEYS };
  for (const [code, ids] of Object.entries(custom)) {
    if (typeof ids === 'string') { map[code] = [ids]; }
    else if (Array.isArray(ids)) { map[code] = ids.filter((x): x is string => typeof x === 'string'); }
  }
  return map;
}

/** The control a key presses on a port's current device, if any. */
export function controlFor(code: string, port: InputPort | undefined, map = keyMap()): string | undefined {
  const device = port?.devices.find(d => d.id === port.current_device);
  const ids = map[code];
  if (!device || !ids) { return undefined; }
  return ids.find(id => device.controls.some(c => c.id === id && c.kind === 'INPUT_CONTROL_KIND_BUTTON'));
}

function GameView() {
  const canvas = useRef<HTMLCanvasElement>(null);
  const host = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState<{ width: number; height: number } | null>(null);
  const [frame, setFrame] = useState(0);
  const [problem, setProblem] = useState<string | null>(null);
  const [focused, setFocused] = useState(false);
  const pressed = useRef(new Set<string>());
  const s = status();
  const d = description();
  const isPaused = !!paused();
  const connected = s.state === 'connected';
  const screen = d?.screens[0];
  const port = d?.input_ports[0];

  // The frame stream, while connected.
  useEffect(() => {
    if (!connected) { return; }
    const ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/console/frames?fps=60`);
    ws.binaryType = 'arraybuffer';
    let image: ImageData | null = null;
    ws.onmessage = e => {
      if (typeof e.data === 'string') { setProblem(JSON.parse(e.data).error ?? null); return; }
      const buffer = e.data as ArrayBuffer;
      const header = new DataView(buffer, 0, HEADER);
      const width = header.getUint32(0, true);
      const height = header.getUint32(4, true);
      const ctx = canvas.current?.getContext('2d');
      if (!ctx || width === 0 || height === 0) { return; }
      if (!image || image.width !== width || image.height !== height) {
        canvas.current!.width = width;
        canvas.current!.height = height;
        image = ctx.createImageData(width, height);
        setSize({ width, height });
      }
      image.data.set(new Uint8ClampedArray(buffer, HEADER, width * height * 4));
      ctx.putImageData(image, 0, 0);
      setFrame(header.getUint32(8, true));
      setProblem(null);
    };
    return () => ws.close();
  }, [connected, s.address]);

  // Input: the keys held now, as one state per change.
  const sendState = () => {
    if (!port) { return; }
    const map = keyMap();
    const controls: Record<string, number> = {};
    for (const [code, ids] of Object.entries(map)) {
      const id = controlFor(code, port, map);
      if (id && ids.length) { controls[id] = Math.max(controls[id] ?? 0, pressed.current.has(code) ? 1 : 0); }
    }
    sendInput(port.id, controls);
  };
  const releaseAll = () => {
    if (pressed.current.size) { pressed.current.clear(); sendState(); }
  };
  useEffect(() => releaseAll, []);

  const aspect = screen && screen.aspect_x && screen.aspect_y ? screen.aspect_x / screen.aspect_y : size ? size.width / size.height : 4 / 3;

  return (
    <div className="game-view">
      <div className="game-toolbar">
        <span className="game-title">{d ? `${d.system.name}${d.game?.title ? ` · ${d.game.title}` : ''}` : 'Game'}</span>
        <span className="muted">{connected ? `${size ? `${size.width}×${size.height} · ` : ''}frame ${frame}` : s.state}</span>
        <span className="spacer" />
        {connected && (
          <>
            <button className="action" title={isPaused ? 'Continue (F5)' : 'Pause (F6)'} onClick={() => void executeCommand(isPaused ? 'console.resume' : 'console.pause')}>
              <Codicon name={isPaused ? 'debug-continue' : 'debug-pause'} />
            </button>
            {hasCapability('execution.frame-advance') && (
              <button className="action" title="Advance one frame" onClick={() => void cdp('Execution', 'FrameAdvance', { count: 1 })}>
                <Codicon name="debug-step-over" />
              </button>
            )}
          </>
        )}
      </div>
      <div className="game-stage" ref={host}>
        {connected ? (
          <canvas
            ref={canvas}
            className={`game-canvas${focused ? ' focused' : ''}`}
            tabIndex={0}
            style={{ aspectRatio: String(aspect) }}
            title={port ? `Click, then play with the keyboard as ${port.name} (arrows, X C Z S, Q E 1 3, Enter)` : undefined}
            onFocus={() => setFocused(true)}
            onBlur={() => { setFocused(false); releaseAll(); }}
            onKeyDown={e => {
              if (!controlFor(e.code, port)) { return; }
              e.preventDefault();
              if (!pressed.current.has(e.code)) { pressed.current.add(e.code); sendState(); }
            }}
            onKeyUp={e => {
              if (!pressed.current.delete(e.code)) { return; }
              e.preventDefault();
              sendState();
            }}
          />
        ) : (
          <div className="game-empty">
            <Codicon name="device-desktop" />
            <p>{s.state === 'launching' ? 'Starting the emulator…' : s.error ?? 'No emulator is running.'}</p>
            {s.state !== 'launching' && <button className="button" onClick={() => void executeCommand('console.start')}>Start Emulator…</button>}
          </div>
        )}
        {problem && <div className="game-problem"><Codicon name="warning" /> {problem}</div>}
        {connected && isPaused && <div className="game-paused">Paused</div>}
      </div>
    </div>
  );
}

export function renderGameView() {
  return <GameView />;
}
