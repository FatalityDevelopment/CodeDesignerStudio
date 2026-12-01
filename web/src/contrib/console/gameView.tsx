// The game view: the target's screen, streamed (server/src/console: /api/console/frames), played with the
// keyboard (the first controller port, while the view has focus) and gamepads (gamepad n drives port n+1),
// through the bindings of the controller screen. Works for every emulator: every CDP server streams frames and
// describes its screens and controls.

import { useCallback, useEffect, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { executeCommand } from '../../platform/commands';
import { cdp, description, hasCapability, paused, sendInput, status } from './consoleService';
import { bindingsFor, controlValues, currentDevice, readGamepad } from './inputMap';

export const GAME_VIEW = 'console.game';

/** Width, height and frame number (u32 each) before the RGBA bytes; see server/src/console/routes.ts. */
const HEADER = 12;

function GameView() {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [size, setSize] = useState<{ width: number; height: number } | null>(null);
  const [frame, setFrame] = useState(0);
  const [problem, setProblem] = useState<string | null>(null);
  const [focused, setFocused] = useState(false);
  const [pads, setPads] = useState(0);
  const keys = useRef(new Set<string>());
  const sent = useRef<Record<string, string>>({});
  const s = status();
  const d = description();
  const isPaused = !!paused();
  const connected = s.state === 'connected';
  const screen = d?.screens[0];
  const firstPort = d?.input_ports[0];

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

  /** Sends each port's state when it changed: the keyboard (port 1) and the gamepad for each port. */
  const push = useCallback(() => {
    const target = description();
    if (!target || status().state !== 'connected') { return; }
    const gamepads = navigator.getGamepads?.() ?? [];
    target.input_ports.forEach((port, i) => {
      const device = currentDevice(port);
      const pad = gamepads[i] ?? null;
      if (!device || (i > 0 && !pad)) { return; }
      const values = controlValues(device, bindingsFor(target.system.id, port), i === 0 ? keys.current : new Set(), pad ? readGamepad(pad) : null);
      const text = JSON.stringify(values);
      if (sent.current[port.id] !== text) {
        sent.current[port.id] = text;
        sendInput(port.id, values);
      }
    });
  }, []);

  // Gamepads: polled each animation frame while the view is open (the Gamepad API has no input events).
  useEffect(() => {
    if (!connected) { return; }
    let frameId = 0;
    const poll = () => {
      setPads((navigator.getGamepads?.() ?? []).filter(Boolean).length);
      push();
      frameId = requestAnimationFrame(poll);
    };
    frameId = requestAnimationFrame(poll);
    return () => cancelAnimationFrame(frameId);
  }, [connected, push]);

  // Leaving the view lets go of everything held.
  useEffect(() => () => { keys.current.clear(); push(); }, [push]);

  const bound = (code: string) => !!d && !!firstPort && code in bindingsFor(d.system.id, firstPort).keyboard;
  const aspect = screen && screen.aspect_x && screen.aspect_y ? screen.aspect_x / screen.aspect_y : size ? size.width / size.height : 4 / 3;

  return (
    <div className="game-view">
      <div className="game-toolbar">
        <span className="game-title">{d ? `${d.system.name}${d.game?.title || d.game?.serial ? ` · ${d.game.title || d.game.serial}` : ''}` : 'Game'}</span>
        <span className="muted">{connected ? `${size ? `${size.width}×${size.height} · ` : ''}frame ${frame}` : s.state}</span>
        {pads > 0 && <span className="muted" title="Gamepads connected: gamepad n plays controller port n"><Codicon name="game" /> {pads}</span>}
        <span className="spacer" />
        {connected && (
          <>
            <button className="action" title="Controllers…" onClick={() => void executeCommand('console.setup', 'controllers')}><Codicon name="settings-gear" /></button>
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
      <div className="game-stage">
        {connected ? (
          <canvas
            ref={canvas}
            className={`game-canvas${focused ? ' focused' : ''}`}
            tabIndex={0}
            style={{ aspectRatio: String(aspect) }}
            title={firstPort ? `Click, then play ${firstPort.name} with the keyboard (Controllers… changes the keys)` : undefined}
            onFocus={() => setFocused(true)}
            onBlur={() => { setFocused(false); keys.current.clear(); push(); }}
            onKeyDown={e => {
              if (!bound(e.code)) { return; }
              e.preventDefault();
              if (!keys.current.has(e.code)) { keys.current.add(e.code); push(); }
            }}
            onKeyUp={e => {
              if (!keys.current.delete(e.code)) { return; }
              e.preventDefault();
              push();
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
