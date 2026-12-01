// What the AI does to the UI, as a user's input would: pointer and mouse events at an element's centre, keys through
// keydown/keyup (so the workbench's keybindings and each view's keys see them), text through the editing commands
// inputs and code editors listen to.

function center(el: Element): { clientX: number; clientY: number } {
  const r = el.getBoundingClientRect();
  return { clientX: r.left + r.width / 2, clientY: r.top + r.height / 2 };
}

function pointer(el: Element, type: string, button = 0, detail = 1): boolean {
  const init = { bubbles: true, cancelable: true, composed: true, view: window, button, buttons: type.endsWith('down') ? 1 << button : 0, detail, ...center(el) };
  const event = type.startsWith('pointer')
    ? new PointerEvent(type, { ...init, pointerId: 1, pointerType: 'mouse', isPrimary: true })
    : new MouseEvent(type, init);
  return el.dispatchEvent(event);
}

function reveal(el: Element): void {
  el.scrollIntoView({ block: 'nearest', inline: 'nearest' });
}

function focusable(el: Element): HTMLElement | null {
  return (el as HTMLElement).closest?.('input, textarea, select, button, a[href], [tabindex], [contenteditable="true"]') as HTMLElement | null;
}

export function click(el: Element, options: { right?: boolean; double?: boolean } = {}): void {
  reveal(el);
  pointer(el, 'pointerover');
  pointer(el, 'mouseover');
  const button = options.right ? 2 : 0;
  const once = (detail: number) => {
    pointer(el, 'pointerdown', button, detail);
    const go = pointer(el, 'mousedown', button, detail);
    if (go) { focusable(el)?.focus({ preventScroll: true }); }
    pointer(el, 'pointerup', button, detail);
    pointer(el, 'mouseup', button, detail);
    if (!options.right) { pointer(el, 'click', button, detail); }
  };
  once(1);
  if (options.double) {
    once(2);
    pointer(el, 'dblclick', 0, 2);
  }
  if (options.right) { pointer(el, 'contextmenu', 2); }
}

export function hover(el: Element): void {
  reveal(el);
  for (const type of ['pointerover', 'pointerenter', 'mouseover', 'mouseenter', 'pointermove', 'mousemove']) { pointer(el, type); }
}

const KEY_NAMES: Record<string, string> = {
  enter: 'Enter', return: 'Enter', escape: 'Escape', esc: 'Escape', tab: 'Tab', space: ' ', backspace: 'Backspace',
  delete: 'Delete', del: 'Delete', home: 'Home', end: 'End', pageup: 'PageUp', pagedown: 'PageDown', insert: 'Insert',
  up: 'ArrowUp', down: 'ArrowDown', left: 'ArrowLeft', right: 'ArrowRight',
  arrowup: 'ArrowUp', arrowdown: 'ArrowDown', arrowleft: 'ArrowLeft', arrowright: 'ArrowRight',
};

/** A key and its modifiers from "ctrl+shift+p", "Enter", "F9". */
export function parseKeys(keys: string): { key: string; code: string; ctrlKey: boolean; shiftKey: boolean; altKey: boolean; metaKey: boolean } {
  const parts = keys.split('+').map(p => p.trim()).filter(Boolean);
  if (!parts.length && keys.includes('+')) { parts.push('+'); }
  const mods = new Set(parts.slice(0, -1).map(p => p.toLowerCase()));
  const raw = parts[parts.length - 1] ?? '';
  const lower = raw.toLowerCase();
  let key = KEY_NAMES[lower] ?? (/^f\d{1,2}$/.test(lower) ? lower.toUpperCase() : raw.length === 1 ? raw : raw);
  const shiftKey = mods.has('shift');
  if (key.length === 1 && /[a-z]/i.test(key)) { key = shiftKey ? key.toUpperCase() : key.toLowerCase(); }
  const code = key.length === 1
    ? (/[a-z]/i.test(key) ? `Key${key.toUpperCase()}` : /\d/.test(key) ? `Digit${key}` : key === ' ' ? 'Space' : '')
    : key;
  return {
    key, code, shiftKey,
    ctrlKey: mods.has('ctrl') || mods.has('control'),
    altKey: mods.has('alt') || mods.has('option'),
    metaKey: mods.has('meta') || mods.has('cmd') || mods.has('win'),
  };
}

/** Inserts text where the caret is, as typing does (inputs, text areas, code editors, terminals). */
function insertText(target: Element, text: string): void {
  if (document.execCommand('insertText', false, text)) { return; }
  // Without an editing host: set the value as React expects and say it changed.
  if (target instanceof HTMLInputElement || target instanceof HTMLTextAreaElement) {
    const proto = target instanceof HTMLInputElement ? HTMLInputElement.prototype : HTMLTextAreaElement.prototype;
    const start = target.selectionStart ?? target.value.length;
    const end = target.selectionEnd ?? target.value.length;
    Object.getOwnPropertyDescriptor(proto, 'value')!.set!.call(target, target.value.slice(0, start) + text + target.value.slice(end));
    target.dispatchEvent(new InputEvent('input', { bubbles: true, inputType: 'insertText', data: text }));
  }
}

export function press(keys: string, target: Element = document.activeElement ?? document.body, repeat = 1): void {
  const k = parseKeys(keys);
  for (let i = 0; i < Math.max(1, Math.min(repeat, 100)); i++) {
    const init = { ...k, bubbles: true, cancelable: true, composed: true, view: window };
    const go = target.dispatchEvent(new KeyboardEvent('keydown', init));
    // A printable key nobody handled types itself.
    if (go && k.key.length === 1 && !k.ctrlKey && !k.altKey && !k.metaKey) { insertText(target, k.key); }
    target.dispatchEvent(new KeyboardEvent('keyup', init));
  }
}

export function type(el: Element | null, text: string, options: { clear?: boolean; submit?: boolean } = {}): void {
  const target = el ?? document.activeElement ?? document.body;
  if (el) {
    reveal(el);
    const f = focusable(el) ?? (el as HTMLElement);
    f.focus?.({ preventScroll: true });
  }
  const focused = document.activeElement ?? target;
  if (options.clear) {
    if (focused instanceof HTMLInputElement || focused instanceof HTMLTextAreaElement) { focused.select(); } else { press('ctrl+a', focused); }
  }
  insertText(focused, text);
  if (options.submit) { press('Enter', focused); }
}

export function scroll(el: Element, dx = 0, dy = 0): void {
  const go = el.dispatchEvent(new WheelEvent('wheel', { bubbles: true, cancelable: true, deltaX: dx, deltaY: dy, deltaMode: 0, ...center(el) }));
  if (go) {
    // The nearest scrollable box takes it.
    let box: Element | null = el;
    while (box && box !== document.body) {
      const s = getComputedStyle(box);
      if ((/(auto|scroll)/.test(s.overflowY) && box.scrollHeight > box.clientHeight) || (/(auto|scroll)/.test(s.overflowX) && box.scrollWidth > box.clientWidth)) { break; }
      box = box.parentElement;
    }
    (box ?? el).scrollBy({ left: dx, top: dy });
  }
}

export function select(el: Element, value: string): string {
  if (!(el instanceof HTMLSelectElement)) { throw new Error('That element is not a drop-down; click it and pick from what opens.'); }
  const option = [...el.options].find(o => o.value === value) ?? [...el.options].find(o => o.text.trim().toLowerCase() === value.trim().toLowerCase());
  if (!option) { throw new Error(`No option "${value}"; it has: ${[...el.options].map(o => o.text).join(', ')}`); }
  Object.getOwnPropertyDescriptor(HTMLSelectElement.prototype, 'value')!.set!.call(el, option.value);
  el.dispatchEvent(new Event('input', { bubbles: true }));
  el.dispatchEvent(new Event('change', { bubbles: true }));
  return option.text;
}
