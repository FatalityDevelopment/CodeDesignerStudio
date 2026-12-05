// Show AI actions: while Claude works the workbench, a pointer of its own glides to what it is about to click, type
// into or scroll, rings it, and says what it is doing in a caption ("Clicking button "Run""); actions without a
// target (keys, commands, emulator and device tools) get the caption alone, by the focus or at the top. The user
// sees every step as it happens; the pointer fades when the AI stops. Off with chat.showAiActions.

import { getSetting } from '../../platform/configuration';

export const SHOW_SETTING = 'chat.showAiActions';

/** How long the pointer takes to reach a target before the action happens. */
const GLIDE_MS = 320;
/** How long the ring and caption stay after an action. */
const LINGER_MS = 1600;
/** The pointer fades after this long without an action. */
const IDLE_MS = 4000;

interface Layer { root: HTMLDivElement; cursor: HTMLDivElement; ring: HTMLDivElement; caption: HTMLDivElement }

let layer: Layer | null = null;
let lingerTimer: ReturnType<typeof setTimeout> | undefined;
let idleTimer: ReturnType<typeof setTimeout> | undefined;

const enabled = () => getSetting<boolean>(SHOW_SETTING) !== false;

function ensureLayer(): Layer {
  if (layer?.root.isConnected) { return layer; }
  const root = document.createElement('div');
  root.className = 'ai-actions';
  root.setAttribute('aria-hidden', 'true');
  const ring = document.createElement('div');
  ring.className = 'ai-ring';
  const cursor = document.createElement('div');
  cursor.className = 'ai-cursor';
  // An arrow pointer with the AI's name beside it.
  cursor.innerHTML = '<svg width="20" height="22" viewBox="0 0 20 22"><path d="M2 1 L2 18 L6.5 13.8 L9.6 20.6 L12.6 19.2 L9.6 12.6 L15.8 12.6 Z" /></svg><span>Claude</span>';
  const caption = document.createElement('div');
  caption.className = 'ai-caption';
  root.append(ring, cursor, caption);
  document.body.append(root);
  // Start at the middle of the window, so the first move is seen.
  cursor.style.transform = `translate(${window.innerWidth / 2}px, ${window.innerHeight / 2}px)`;
  layer = { root, cursor, ring, caption };
  return layer;
}

function keepAlive(l: Layer): void {
  l.root.classList.add('visible');
  clearTimeout(idleTimer);
  idleTimer = setTimeout(() => l.root.classList.remove('visible'), IDLE_MS);
}

function placeCaption(l: Layer, text: string, x: number, y: number): void {
  l.caption.textContent = text;
  l.caption.classList.add('shown');
  const width = Math.min(360, window.innerWidth - 16);
  l.caption.style.maxWidth = `${width}px`;
  // Below and right of the pointer, kept on screen.
  const left = Math.max(8, Math.min(x + 18, window.innerWidth - width - 8));
  const top = y + 44 > window.innerHeight - 40 ? y - 34 : y + 34;
  l.caption.style.transform = `translate(${left}px, ${Math.max(8, top)}px)`;
}

function linger(l: Layer): void {
  clearTimeout(lingerTimer);
  lingerTimer = setTimeout(() => { l.ring.classList.remove('shown'); l.caption.classList.remove('shown'); }, LINGER_MS);
}

const wait = (ms: number) => new Promise<void>(resolve => setTimeout(resolve, ms));

/** Glides the pointer to `el`, rings it and captions it; resolves when it has arrived (act then). */
export async function pointAt(el: Element, caption: string): Promise<void> {
  if (!enabled()) { return; }
  el.scrollIntoView?.({ block: 'nearest', inline: 'nearest' });
  const l = ensureLayer();
  keepAlive(l);
  const r = el.getBoundingClientRect();
  const x = r.left + Math.min(r.width / 2, 40);
  const y = r.top + r.height / 2;
  l.cursor.style.transform = `translate(${x}px, ${y}px)`;
  Object.assign(l.ring.style, { transform: `translate(${r.left - 3}px, ${r.top - 3}px)`, width: `${r.width + 6}px`, height: `${r.height + 6}px` });
  l.ring.classList.add('shown');
  placeCaption(l, caption, x, y);
  linger(l);
  await wait(GLIDE_MS);
}

/** A caption for an action with no element: by the focused element when there is one, else at the top. */
export function announce(caption: string): void {
  if (!enabled()) { return; }
  const l = ensureLayer();
  keepAlive(l);
  const focus = document.activeElement && document.activeElement !== document.body ? document.activeElement.getBoundingClientRect() : null;
  const x = focus ? focus.left + Math.min(focus.width / 2, 40) : window.innerWidth / 2 - 80;
  const y = focus ? focus.top + focus.height / 2 : 40;
  if (focus) { l.cursor.style.transform = `translate(${x}px, ${y}px)`; }
  l.ring.classList.remove('shown');
  placeCaption(l, caption, x, y);
  linger(l);
}

/** A short caption for any tool call ("ps2_press {"buttons":["cross"]}" → "Controller: pressing cross"). */
export function toolCaption(name: string, input: unknown): string {
  const tool = name.replace(/^mcp__.+?__/, '');
  const args = (input ?? {}) as Record<string, unknown>;
  const list = (v: unknown) => (Array.isArray(v) ? v.join(', ') : String(v ?? ''));
  switch (tool) {
    case 'ps2_press': return `Controller: pressing ${list(args.buttons)}`;
    case 'ps2_hold': return `Controller: holding ${list(args.buttons) || 'sticks'}`;
    case 'ps2_release': return 'Controller: letting go';
    case 'ps2_frame_advance': return `Running ${args.fields ?? 'a few'} fields, then pausing`;
    case 'ps2_screenshot': return 'Looking at the game screen';
    case 'ps2_pause': return 'Pausing the emulator';
    case 'ps2_resume': return 'Resuming the emulator';
    case 'ps2_read_memory': return `Reading memory at ${args.address ?? ''}`;
    case 'ps2_write_memory': return `Writing memory at ${args.address ?? ''}`;
    case 'ps2_disassemble': return `Reading code at ${args.address ?? 'the PC'}`;
    case 'ps2_set_breakpoint': return `Setting a breakpoint at ${args.address ?? ''}`;
    case 'device_list': return 'Looking at what is connected';
    case 'device_storage': return `${String(args.action ?? 'Changing')} ${args.slot ?? ''}${args.path ? `: ${args.path}` : ''}`.replace(/^\w/, c => c.toUpperCase());
    case 'device_expansion': return `Fitting ${args.option ?? ''} in ${args.slot ?? ''}`;
    case 'ps2_card_list': return `Looking in ${args.card ?? 'a memory card'}${args.save ? `/${args.save}` : ''}`;
    case 'ps2_card_extract': return `Copying ${args.save ?? ''}${args.file ? `/${args.file}` : ''} off ${args.card ?? 'a memory card'}`;
    case 'ps2_card_import': return `Putting ${args.from ?? 'a save'} on ${args.card ?? 'a memory card'}`;
    case 'ps2_card_delete': return `Deleting ${args.save ?? ''} from ${args.card ?? 'a memory card'}`;
    case 'ps2_hdd_list': return `Looking in ${args.disk ?? 'a hard disk'}${args.path ? `/${args.path}` : ''}`;
    case 'ps2_hdd_extract': return `Copying ${args.path ?? ''} off ${args.disk ?? 'a hard disk'}`;
    default: return tool.replace(/^(ps2|ui)_/, '').replace(/_/g, ' ').replace(/^\w/, c => c.toUpperCase());
  }
}
