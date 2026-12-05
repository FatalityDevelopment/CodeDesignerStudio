// The game view: the target's screens, streamed (server/src/console: /api/console/frames) and drawn together as
// Describe places them (the DS's two, top above bottom), played with the keyboard (the first controller port, while
// the view has focus), gamepads (gamepad n drives port n+1) through the bindings of the controller screen, and the
// mouse on a touch screen. Works for every emulator: every CDP server streams frames and describes its screens and
// controls.

import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { executeCommand } from '../../platform/commands';
import { cdp, description, hasCapability, paused, sendInput, sendPointer, status } from './consoleService';
import { bindingsFor, controlValues, currentDevice, readGamepad } from './inputMap';
import { layoutScreens, screenAt } from './screenLayout';

export const GAME_VIEW = 'console.game';

/** Width, height, frame number and screen id length (u32 each), then the screen id and the RGBA bytes; see
 *  server/src/console/routes.ts. */
const HEADER = 16;

function GameView() {
  const canvas = useRef<HTMLCanvasElement>(null);
  const [size, setSize] = useState<{ width: number; height: number } | null>(null);
  const [frame, setFrame] = useState(0);
  const latestFrame = useRef(0);
  const [fps, setFps] = useState<number | null>(null);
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
  // Several screens are drawn into one picture, each frame into its screen's place.
  const layout = useMemo(() => layoutScreens(d?.screens ?? []), [d]);
  const layoutRef = useRef(layout);
  layoutRef.current = layout;
  // The touch screen's pointer control, and whether the pen is down.
  const touch = firstPort ? currentDevice(firstPort)?.controls.find(c => c.kind === 'INPUT_CONTROL_KIND_POINTER') : undefined;
  const pen = useRef(false);

  // The frame stream, while connected.
  useEffect(() => {
    if (!connected) { return; }
    const ws = new WebSocket(`${location.protocol === 'https:' ? 'wss' : 'ws'}://${location.host}/api/console/frames?fps=60`);
    ws.binaryType = 'arraybuffer';
    const images = new Map<string, ImageData>();
    const decoder = new TextDecoder();
    ws.onmessage = e => {
      if (typeof e.data === 'string') { setProblem(JSON.parse(e.data).error ?? null); return; }
      const buffer = e.data as ArrayBuffer;
      const header = new DataView(buffer, 0, HEADER);
      const width = header.getUint32(0, true);
      const height = header.getUint32(4, true);
      const idLength = header.getUint32(12, true);
      const id = decoder.decode(new Uint8Array(buffer, HEADER, idLength));
      const ctx = canvas.current?.getContext('2d');
      if (!ctx || width === 0 || height === 0) { return; }
      // A screen of several goes in its place; a lone screen, or all of them composed, fills the picture.
      const l = layoutRef.current;
      const place = l.screens.length > 1 ? l.screens.find(s => s.id === id) : undefined;
      const [pictureWidth, pictureHeight] = place ? [l.width, l.height] : [width, height];
      if (canvas.current!.width !== pictureWidth || canvas.current!.height !== pictureHeight) {
        canvas.current!.width = pictureWidth;
        canvas.current!.height = pictureHeight;
        setSize({ width: pictureWidth, height: pictureHeight });
      }
      const key = `${id}:${width}x${height}`;
      let image = images.get(key);
      if (!image) { image = ctx.createImageData(width, height); images.set(key, image); }
      image.data.set(new Uint8ClampedArray(buffer, HEADER + idLength, width * height * 4));
      ctx.putImageData(image, place?.x ?? 0, place?.y ?? 0);
      latestFrame.current = header.getUint32(8, true);
      setFrame(latestFrame.current);
      setProblem(null);
    };
    return () => ws.close();
  }, [connected, s.address]);

  // The frame rate: the emulator's frames per second of real time, measured once a second from its frame counter
  // (the stream may skip frames; the counter does not).
  useEffect(() => {
    if (!connected) { setFps(null); return; }
    let last = { frame: latestFrame.current, time: performance.now() };
    const timer = setInterval(() => {
      const now = { frame: latestFrame.current, time: performance.now() };
      const frames = now.frame - last.frame;
      setFps(frames >= 0 ? frames * 1000 / (now.time - last.time) : null);
      last = now;
    }, 1000);
    return () => clearInterval(timer);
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
  const aspect = layout.screens.length > 1 ? layout.width / layout.height
    : screen && screen.aspect_x && screen.aspect_y ? screen.aspect_x / screen.aspect_y : size ? size.width / size.height : 4 / 3;

  /** The mouse on a touch screen: the pen, in that screen's pixels, while the button is held. */
  const touchAt = (e: React.PointerEvent<HTMLCanvasElement>, pressed: boolean) => {
    if (!firstPort || !touch) { return; }
    // The picture is the layout, scaled to fit: its points are the described screens' pixels.
    const r = e.currentTarget.getBoundingClientRect();
    const hit = screenAt(layout, (e.clientX - r.left) / r.width * layout.width, (e.clientY - r.top) / r.height * layout.height);
    if (!pressed || !hit?.screen.touch) {
      if (pen.current) { pen.current = false; sendPointer(firstPort.id, touch.id, null); }
      return;
    }
    pen.current = true;
    sendPointer(firstPort.id, touch.id, { screen: hit.screen.id, x: Math.floor(hit.x), y: Math.floor(hit.y), pressed: true });
  };

  return (
    <div className="game-view">
      <div className="game-toolbar">
        <span className="game-title">{d ? `${d.system.name}${d.game?.title || d.game?.serial ? ` · ${d.game.title || d.game.serial}` : ''}` : 'Game'}</span>
        {connected && d?.renderer && <span className="muted" title="How the emulator draws (Ps2Emulator: Renderer and GPU settings)">{d.renderer}</span>}
        {connected && fps !== null && <span className="muted" title="Frames the emulator ran in the last second">{isPaused ? 'paused' : `${fps.toFixed(fps < 10 ? 1 : 0)} FPS`}</span>}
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
            title={firstPort ? `Click, then play ${firstPort.name} with the keyboard (Controllers… changes the keys)${touch ? '; click or drag on the touch screen to touch it' : ''}` : undefined}
            onPointerDown={e => { e.currentTarget.setPointerCapture(e.pointerId); touchAt(e, true); }}
            onPointerMove={e => { if (pen.current) { touchAt(e, true); } }}
            onPointerUp={e => touchAt(e, false)}
            onPointerCancel={e => touchAt(e, false)}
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
