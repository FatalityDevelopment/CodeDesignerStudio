// The virtual controller, as Code Designer's: the console's controller picture, live. Clicking a button presses it in
// the game (Shift-click holds it), the sticks drag, and the keys bound in Console Setup work while it has the focus.
// It lights up whatever is sent (keyboard, gamepad or clicks) and, once the game's pad word is known, what the game
// reads (orange). Beside it, the Joker builder: a button combination, the pad word's address (found live or from the
// game's cheats), and the activator code around the codes to gate. The Joker panel collapses (the toolbar's panel
// button, or F11 with the controller focused) so only the controller shows while playing.

import { useEffect, useMemo, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { loadJson, saveJson } from '../../base/storage';
import { controllerArt, type ControllerArt } from '../../platform/consoles';
import { error as showError, info } from '../../platform/notifications';
import * as editors from '../../workbench/editorService';
import { fromBase64 } from './cdp';
import { addCheats, cheatLists } from './cheatLists';
import { showCheatManager } from './cheatManager';
import { parseCodeText } from './cheatModel';
import { cdp, description, portInput, sendInput, status } from './consoleService';
import { bindingsFor, controlValues, currentDevice, isAxis } from './inputMap';
import {
  PAD_LABEL, codeLines, comboLabel, isPadButton, jokerCode, jokerHex, padButtons, padCandidates, padCandidatesInCodes,
  padValue, sortCombo, type PadButton, type PadCandidate, type PadEncoding,
} from './jokerCodes';

export const CONTROLLER = 'console.controller';

export function showController(): void {
  editors.openEditor({ typeId: CONTROLLER, resource: 'console-controller', title: 'Controller', icon: 'game' });
}

export function renderController() {
  return <Controller />;
}

/** Glow colours, as the buttons' own. */
const GLOW: Record<string, string> = {
  triangle: '#4ec9b0', circle: '#f48771', cross: '#569cd6', square: '#c586c0', start: '#9cdcfe', select: '#9cdcfe',
  l1: '#569cd6', l2: '#569cd6', r1: '#569cd6', r2: '#569cd6', up: '#dcdcaa', down: '#dcdcaa', left: '#dcdcaa', right: '#dcdcaa',
};
const GAME_GLOW = '#ffb454';
/** A momentary click holds the button this long, so the game sees it for a few frames. */
const TAP_MS = 120;
/** How often the game's pad word is read. */
const PAD_POLL_MS = 100;
/** EE RAM, where pad words are. */
const EE_RAM = { space: 'ee-ram', address: 0, length: 0x200_0000 };

type Mode = 'play' | 'build';

interface Saved {
  mode?: Mode; combo?: PadButton[]; address?: string; polarity?: 'low' | 'high'; swap?: boolean; body?: string; each?: boolean;
  /** The Joker panel is collapsed. */
  collapsed?: boolean;
}

function Controller() {
  const d = description();
  const connected = status().state === 'connected';
  const [portId, setPortId] = useState(() => d?.input_ports[0]?.id ?? '');
  const port = d?.input_ports.find(p => p.id === portId) ?? d?.input_ports[0];
  const device = currentDevice(port);
  const art = d && device ? controllerArt(d.system.id, device.id) : undefined;

  const saved = useMemo(() => loadJson<Saved>('controller.joker', {}), []);
  const [mode, setMode] = useState<Mode>(saved.mode ?? 'play');
  const [combo, setCombo] = useState<PadButton[]>(saved.combo ?? []);
  const [address, setAddress] = useState(saved.address ?? '');
  const [polarity, setPolarity] = useState<'low' | 'high'>(saved.polarity ?? 'low');
  const [swap, setSwap] = useState(saved.swap ?? false);
  const [body, setBody] = useState(saved.body ?? '');
  const [each, setEach] = useState(saved.each ?? false);
  const [found, setFound] = useState<PadCandidate[]>([]);
  const [finding, setFinding] = useState(false);
  const [capturing, setCapturing] = useState(false);
  const [gameWord, setGameWord] = useState<number | null>(null);

  const [collapsed, setCollapsed] = useState(saved.collapsed ?? false);
  useEffect(() => { saveJson('controller.joker', { mode, combo, address, polarity, swap, body, each, collapsed }); }, [mode, combo, address, polarity, swap, body, each, collapsed]);
  useEffect(() => { if (!port && d?.input_ports[0]) { setPortId(d.input_ports[0].id); } }, [d]);

  // ── Driving the game ──────────────────────────────────────────────────────────────────────────────────────────────
  /** What the picture holds: clicked buttons, held keys, stick positions (-1..1). */
  const held = useRef(new Set<string>());
  const keys = useRef(new Set<string>());
  const sticks = useRef<Record<string, [number, number]>>({});
  const [, redraw] = useState(0);

  const push = () => {
    if (!port || !device || !connected) { return; }
    const values: Record<string, number> = {};
    const keyed = controlValues(device, bindingsFor(d!.system.id, port), keys.current, null);
    for (const c of device.controls) {
      if (isAxis(c)) { continue; }
      if (held.current.has(c.id) || (keyed[c.id] ?? 0) > 0) { values[c.id] = c.max || 1; }
    }
    for (const st of art?.sticks ?? []) {
      const pos = sticks.current[st.x];
      const keyMoved = [st.x, st.y].some(id => { const c = device.controls.find(x => x.id === id); return c && keyed[id] !== undefined && keyed[id] !== (c.min + c.max) / 2; });
      if (pos) {
        for (const [id, v] of [[st.x, pos[0]], [st.y, pos[1]]] as const) {
          const c = device.controls.find(x => x.id === id);
          if (c) { values[id] = Math.round((c.min + c.max) / 2 + v * (c.max - c.min) / 2); }
        }
      } else if (keyMoved) {
        values[st.x] = keyed[st.x];
        values[st.y] = keyed[st.y];
      }
    }
    sendInput(port.id, values, 'virtual');
    redraw(n => n + 1);
  };
  // Leaving the tab (or changing port) lets go of everything it held.
  useEffect(() => () => {
    held.current.clear(); keys.current.clear(); sticks.current = {};
    if (port) { sendInput(port.id, {}, 'virtual'); }
  }, [port?.id]);

  const tap = (id: string) => {
    held.current.add(id);
    push();
    setTimeout(() => { held.current.delete(id); push(); }, TAP_MS);
  };

  const onButton = (id: string, e: React.PointerEvent) => {
    if (mode === 'build') {
      if (isPadButton(id)) { setCombo(c => (c.includes(id) ? c.filter(x => x !== id) : sortCombo([...c, id]))); }
      return;
    }
    if (e.shiftKey) {
      if (held.current.has(id)) { held.current.delete(id); } else { held.current.add(id); }
      push();
      return;
    }
    held.current.add(id);
    push();
    const up = () => {
      window.removeEventListener('pointerup', up);
      setTimeout(() => { held.current.delete(id); push(); }, TAP_MS);
    };
    window.addEventListener('pointerup', up);
  };

  // ── What is pressed and what the game reads ──────────────────────────────────────────────────────────────────────
  const live = port ? portInput()[port.id] ?? {} : {};
  const enc: PadEncoding = { polarity, swap };
  const padAddress = /^(0x)?[0-9a-f]{1,8}$/i.test(address.trim()) ? (parseInt(address.trim().replace(/^0x/i, ''), 16) & 0x01ff_ffff) : null;
  const gameButtons = gameWord === null ? [] : padButtons(gameWord, enc);

  useEffect(() => {
    if (!connected || padAddress === null) { setGameWord(null); return; }
    let stopped = false;
    const read = async () => {
      try {
        const r = await cdp<{ data: string }>('Memory', 'Read', { range: { space: 'ee-ram', address: padAddress, length: 2 }, peek: true });
        const b = fromBase64(r.data);
        if (!stopped) { setGameWord(b.length === 2 ? b[0] | (b[1] << 8) : null); }
      } catch { if (!stopped) { setGameWord(null); } }
    };
    void read();
    const timer = setInterval(read, PAD_POLL_MS);
    return () => { stopped = true; clearInterval(timer); };
  }, [connected, padAddress]);

  // Capture: the largest combination held until everything is let go.
  const captureBest = useRef<PadButton[]>([]);
  useEffect(() => {
    if (!capturing) { return; }
    const pressed = Object.entries(live).filter(([id, v]) => isPadButton(id) && v > 0).map(([id]) => id as PadButton);
    if (pressed.length > captureBest.current.length) { captureBest.current = sortCombo(pressed); }
    if (!pressed.length && captureBest.current.length) {
      setCombo(captureBest.current);
      captureBest.current = [];
      setCapturing(false);
    }
  });

  // ── Finding the pad word ─────────────────────────────────────────────────────────────────────────────────────────
  const fromCheats = useMemo(() => {
    const codes = cheatLists().flatMap(l => l.list.cheats).flatMap(c => codeLines(c.source))
      .map(line => parseCodeText({ code: line.slice(0, 8), value: line.slice(9) }));
    return padCandidatesInCodes(codes);
  }, [cheatLists()]);

  /** Holds the combo for a moment and compares EE RAM before and while it is held; keeps the halfwords that went from
   *  "nothing pressed" to the combo and back. */
  const findLive = async () => {
    if (!port || combo.length < 2) { showError('Pick a combination of two or more buttons first: one button matches too much.'); return; }
    setFinding(true);
    const ids: string[] = [];
    const wait = (ms: number) => new Promise(r => setTimeout(r, ms));
    try {
      held.current.clear(); push();
      await wait(250);
      const before = await cdp<{ id: string }>('Snapshots', 'Take', { name: 'joker: idle', ranges: [EE_RAM] });
      ids.push(before.id);
      for (const b of combo) { held.current.add(b); }
      push();
      await wait(350);
      const during = await cdp<{ id: string }>('Snapshots', 'Take', { name: 'joker: held', ranges: [EE_RAM] });
      ids.push(during.id);
      held.current.clear(); push();
      const diff = await cdp<{ changes?: Array<{ range: { address: string | number }; before: string; after: string }> }>('Snapshots', 'Diff', { from: before.id, to: during.id, limit: 200_000 });
      const changes = (diff.changes ?? []).map(c => ({ address: Number(c.range.address), before: fromBase64(c.before), after: fromBase64(c.after) }));
      let candidates = padCandidates(changes, combo);
      await wait(350);
      // Let go: a pad word reads "nothing pressed" again.
      if (candidates.length) {
        const now = await cdp<{ results: Array<{ data: string }> }>('Memory', 'ReadMany', {
          ranges: candidates.map(c => ({ space: 'ee-ram', address: c.address, length: 2 })), peek: true,
        });
        candidates = candidates.filter((c, k) => {
          const b = fromBase64(now.results[k]?.data ?? '');
          return b.length === 2 && (b[0] | (b[1] << 8)) === padValue([], c.enc);
        });
      }
      setFound(candidates);
      if (candidates.length) {
        choose(candidates[0]);
        info(`Found ${candidates.length} place${candidates.length === 1 ? '' : 's'} the game keeps the pad word; using ${jokerHex(candidates[0].address, 8)}.`);
      } else {
        showError('No pad word found: is the game reading the controller (not paused, not loading)? Try again in a menu or in play.');
      }
    } catch (err) {
      showError(`Finding the pad word: ${(err as Error).message}`);
    } finally {
      for (const id of ids) { await cdp('Snapshots', 'Drop', { id }).catch(() => {}); }
      held.current.clear(); push();
      setFinding(false);
    }
  };
  const choose = (c: PadCandidate) => { setAddress(jokerHex(c.address, 8)); setPolarity(c.enc.polarity); setSwap(c.enc.swap); };

  const bodyLines = codeLines(body);
  const code = padAddress === null ? [] : jokerCode(padAddress, padValue(combo, enc), bodyLines, each);
  const codeText = code.join('\n');

  // ── Keyboard: the bindings from Console Setup, while the tab has the focus ─────────────────────────────────────────
  const onKey = (e: React.KeyboardEvent, down: boolean) => {
    if ((e.target as HTMLElement).closest('input, textarea, select')) { return; }
    if (!port || !d || !(e.code in bindingsFor(d.system.id, port).keyboard)) { return; }
    e.preventDefault();
    if (down) { keys.current.add(e.code); } else { keys.current.delete(e.code); }
    push();
  };

  if (!d || !port) { return <div className="ctl-empty">Start or attach an emulator to use its controller.</div>; }
  if (!art || !device) { return <div className="ctl-empty">The {d.system.name} pack has no picture of {device?.name ?? 'this controller'}.</div>; }

  return (
    <div className={`ctl${collapsed ? ' collapsed' : ''}`} tabIndex={0}
      onKeyDown={e => { if (e.key === 'F11') { e.preventDefault(); setCollapsed(c => !c); return; } onKey(e, true); }}
      onKeyUp={e => onKey(e, false)} onBlur={() => { keys.current.clear(); push(); }}>
      <div className="cd-toolbar">
        <select className="cd-tool" value={port.id} onChange={e => setPortId(e.target.value)} aria-label="Port">
          {d.input_ports.map(p => <option key={p.id} value={p.id}>{p.name}</option>)}
        </select>
        <span className="ctl-seg">
          <button className={`cd-tool${mode === 'play' ? ' active' : ''}`} title="Clicks press buttons in the game" onClick={() => setMode('play')}><Codicon name="play" /><span>Play</span></button>
          <button className={`cd-tool${mode === 'build' ? ' active' : ''}`} title="Clicks pick the Joker combination" onClick={() => setMode('build')}><Codicon name="tools" /><span>Build Joker</span></button>
        </span>
        <span className="spacer" />
        <span className="muted">{mode === 'play' ? 'Click to press, Shift-click to hold, drag the sticks; your keys work while this has the focus.' : 'Click buttons to add them to the combination.'}</span>
        {!connected && <span className="muted">No emulator</span>}
        <button className={`cd-tool${collapsed ? '' : ' active'}`} title={collapsed ? 'Show the Joker panel (F11)' : 'Hide the Joker panel: only the controller (F11)'}
          aria-pressed={!collapsed} onClick={() => setCollapsed(c => !c)}>
          <Codicon name={collapsed ? 'layout-sidebar-right-off' : 'layout-sidebar-right'} />
        </button>
      </div>
      <div className="ctl-body">
        <div className="ctl-stage">
          <Pad art={art} ranges={Object.fromEntries(device.controls.map(c => [c.id, [c.min, c.max] as [number, number]]))} live={live} game={gameButtons} combo={mode === 'build' ? combo : []} mode={mode}
            onButton={onButton}
            onStick={(id, pos) => { if (pos) { sticks.current[id] = pos; } else { delete sticks.current[id]; } push(); }}
            onStickPress={id => (mode === 'build' ? isPadButton(id) && setCombo(c => (c.includes(id) ? c.filter(x => x !== id) : sortCombo([...c, id]))) : tap(id))} />
          <div className="ctl-legend">
            <span><span className="ctl-key sent" /> sent to the game</span>
            <span><span className="ctl-key game" /> the game reads{padAddress === null ? ' (set the pad word address)' : ''}</span>
            {mode === 'build' && <span><span className="ctl-key combo" /> in the combination</span>}
            {held.current.size > 0 && <button className="link-button" onClick={() => { held.current.clear(); push(); }}>Release held ({[...held.current].map(id => PAD_LABEL[id as PadButton] ?? id).join(', ')})</button>}
          </div>
        </div>

        {!collapsed && <aside className="ctl-joker">
          <div className="ctl-title">Joker</div>
          <div className="ctl-row">
            <span className="ctl-combo">{comboLabel(combo)}</span>
            <span className="spacer" />
            <button className={`cd-tool${capturing ? ' active' : ''}`} title="Hold a combination on your keyboard or gamepad (or click it), then let go" onClick={() => { captureBest.current = []; setCapturing(!capturing); }}>
              <Codicon name="record" /><span>{capturing ? 'Press it…' : 'Capture'}</span>
            </button>
            <button className="cd-tool" title="Clear the combination" disabled={!combo.length} onClick={() => setCombo([])}><Codicon name="clear-all" /></button>
          </div>

          <div className="ctl-title">Pad word</div>
          <div className="ctl-row">
            <input className="input ctl-addr" placeholder="Address" spellCheck={false} value={address} onChange={e => setAddress(e.target.value)} />
            <select className="cd-tool" value={polarity} onChange={e => setPolarity(e.target.value as 'low' | 'high')} title="How a pressed button reads">
              <option value="low">Pressed = 0</option>
              <option value="high">Pressed = 1</option>
            </select>
            <label className="ctl-check" title="The two bytes are swapped"><input type="checkbox" checked={swap} onChange={e => setSwap(e.target.checked)} /> Swap</label>
          </div>
          <div className="ctl-row">
            <button className="cd-tool" disabled={!connected || finding || combo.length < 2} title="Hold the combination for a moment and find where the game keeps the pad word" onClick={() => void findLive()}>
              <Codicon name={finding ? 'loading' : 'search'} /><span>{finding ? 'Finding…' : 'Find live'}</span>
            </button>
            {gameWord !== null && <span className="muted">reads {jokerHex(gameWord, 4)}: {comboLabel(gameButtons)}</span>}
          </div>
          {[...found, ...fromCheats].length > 0 && (
            <div className="ctl-candidates">
              {[...found, ...fromCheats].slice(0, 8).map(c => (
                <button key={`${c.source}${c.address}`} className={`ctl-candidate${padAddress === c.address ? ' selected' : ''}`} onClick={() => choose(c)}>
                  <span className="mono">{jokerHex(c.address, 8)}</span>
                  <span className="muted">{c.enc.polarity === 'low' ? 'pressed = 0' : 'pressed = 1'}{c.enc.swap ? ', swapped' : ''} · {c.source}</span>
                </button>
              ))}
            </div>
          )}

          <div className="ctl-title">Codes to gate</div>
          <textarea className="input ctl-body-codes" spellCheck={false} value={body} onChange={e => setBody(e.target.value)} placeholder={'20123456 000003E8\n(none: just the activator line)'} />
          <label className="ctl-check"><input type="checkbox" checked={each} onChange={e => setEach(e.target.checked)} /> A compare before each line</label>

          <div className="ctl-title">Code</div>
          <pre className="cm-codes ctl-code">{padAddress === null ? 'Set the pad word address.' : codeText}</pre>
          <div className="ctl-row">
            <button className="cd-tool" disabled={!code.length} onClick={() => void navigator.clipboard.writeText(codeText).then(() => info('Copied the Joker code.'))}><Codicon name="copy" /><span>Copy</span></button>
            <button className="cd-tool active" disabled={!code.length || !combo.length || !bodyLines.length}
              title={bodyLines.length ? 'Add the Joker as a cheat' : 'Add codes to gate first: a compare line on its own gates whatever cheat comes after it in the list'}
              onClick={() => { addCheats([{ name: `Joker: ${comboLabel(combo)}`, enabled: true, source: codeText }]); showCheatManager(); }}>
              <Codicon name="add" /><span>Add to Cheat Manager</span>
            </button>
          </div>
        </aside>}
      </div>
    </div>
  );
}

/** The picture with its buttons and sticks: glows for what is sent, the game reads and the combination. */
function Pad({ art, ranges, live, game, combo, mode, onButton, onStick, onStickPress }: {
  art: ControllerArt; ranges: Record<string, [number, number]>; live: Record<string, number>; game: readonly string[]; combo: readonly string[]; mode: Mode;
  onButton: (id: string, e: React.PointerEvent) => void;
  onStick: (xAxis: string, pos: [number, number] | null) => void;
  onStickPress: (button: string) => void;
}) {
  const svg = useRef<SVGSVGElement>(null);
  const W = art.width;
  const H = art.height;
  const point = (e: { clientX: number; clientY: number }) => {
    const r = svg.current!.getBoundingClientRect();
    return [(e.clientX - r.left) / r.width * W, (e.clientY - r.top) / r.height * H] as const;
  };
  const shapeOf = (id: string, [px, py]: [number, number]) =>
    art.shapes?.[id] ?? { cx: px / 100 * W, cy: py / 100 * H, r: W * 0.025 };

  return (
    <div className="ctl-pad" style={{ aspectRatio: `${W} / ${H}` }}>
      <img src={art.image} alt="Controller" draggable={false} />
      <svg ref={svg} viewBox={`0 0 ${W} ${H}`} className={`ctl-overlay ${mode}`}>
        <defs>
          <filter id="ctl-glow" x="-50%" y="-50%" width="200%" height="200%"><feGaussianBlur stdDeviation="6" /></filter>
        </defs>
        {Object.entries(art.buttons).map(([id, at]) => {
          const s = shapeOf(id, at);
          const sent = (live[id] ?? 0) > 0;
          const reads = game.includes(id);
          const picked = combo.includes(id);
          const colour = GLOW[id] ?? '#9cdcfe';
          const draw = (props: React.SVGProps<SVGElement>) => ('r' in s
            ? <circle cx={s.cx} cy={s.cy} r={s.r} {...props as React.SVGProps<SVGCircleElement>} />
            : <rect x={s.x} y={s.y} width={s.w} height={s.h} rx={10} {...props as React.SVGProps<SVGRectElement>} />);
          return (
            <g key={id} className="ctl-button" onPointerDown={e => { e.preventDefault(); onButton(id, e); }}>
              {sent && draw({ fill: colour, opacity: 0.55, filter: 'url(#ctl-glow)' })}
              {sent && draw({ fill: colour, opacity: 0.35 })}
              {reads && draw({ fill: 'none', stroke: GAME_GLOW, strokeWidth: 5 })}
              {picked && draw({ fill: 'none', stroke: '#ffffff', strokeWidth: 4, strokeDasharray: '10 6' })}
              {draw({ fill: 'transparent', className: 'ctl-hit' })}
              <title>{PAD_LABEL[id as PadButton] ?? id}</title>
            </g>
          );
        })}
        {(art.sticks ?? []).map(st => {
          const cx = st.at[0] / 100 * W;
          const cy = st.at[1] / 100 * H;
          const travel = (st.travel ?? st.radius * 0.4) / 100 * W;
          const capR = (st.cap ?? st.radius * 0.6) / 100 * W;
          const hit = st.radius / 100 * W;
          const axis = (id: string) => {
            const v = live[id];
            const [min, max] = ranges[id] ?? [0, 255];
            const centre = (min + max) / 2;
            return v === undefined || max === min ? 0 : Math.max(-1, Math.min(1, (v - centre) / ((max - min) / 2)));
          };
          const dx = axis(st.x) * travel;
          const dy = axis(st.y) * travel;
          const pressed = st.press ? (live[st.press] ?? 0) > 0 : false;
          const reads = st.press ? game.includes(st.press) : false;
          const picked = st.press ? combo.includes(st.press) : false;
          const moved = Math.abs(dx) + Math.abs(dy) > 1;
          const down = (e: React.PointerEvent) => {
            e.preventDefault();
            const start = point(e);
            let dragged = false;
            try { (e.target as Element).setPointerCapture?.(e.pointerId); } catch { /* not a live pointer */ }
            const move = (ev: PointerEvent) => {
              const [x, y] = point(ev);
              if (!dragged && Math.hypot(x - start[0], y - start[1]) < 6) { return; }
              dragged = true;
              let ox = (x - cx) / travel;
              let oy = (y - cy) / travel;
              const len = Math.hypot(ox, oy);
              if (len > 1) { ox /= len; oy /= len; }
              onStick(st.x, [ox, oy]);
            };
            const up = () => {
              window.removeEventListener('pointermove', move);
              window.removeEventListener('pointerup', up);
              if (dragged) { onStick(st.x, null); } else if (st.press) { onStickPress(st.press); }
            };
            window.addEventListener('pointermove', move);
            window.addEventListener('pointerup', up);
          };
          return (
            <g key={st.x} className="ctl-stick" onPointerDown={down}>
              <circle cx={cx} cy={cy} r={hit} fill="transparent" className="ctl-hit" />
              {(moved || pressed) && <circle cx={cx + dx} cy={cy + dy} r={capR} fill="#c586c0" opacity={pressed ? 0.5 : 0.25} filter="url(#ctl-glow)" />}
              <circle cx={cx + dx} cy={cy + dy} r={capR} fill="none" stroke={moved || pressed ? '#c586c0' : 'transparent'} strokeWidth={4} />
              {reads && <circle cx={cx} cy={cy} r={capR + 6} fill="none" stroke={GAME_GLOW} strokeWidth={5} />}
              {picked && <circle cx={cx} cy={cy} r={capR + 6} fill="none" stroke="#ffffff" strokeWidth={4} strokeDasharray="10 6" />}
              <title>{st.press ? `${PAD_LABEL[st.press as PadButton] ?? st.press}: drag to move, click to press` : 'Drag to move'}</title>
            </g>
          );
        })}
      </svg>
    </div>
  );
}
