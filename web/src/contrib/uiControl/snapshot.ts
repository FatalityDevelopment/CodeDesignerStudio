// The UI as the AI reads it: the visible DOM turned into an indented outline of what a user sees (roles, names,
// text, values, states), every element one can act on numbered [ref N]. Wrappers without text or meaning fold away;
// a code editor shows its visible lines, a terminal its last lines, a canvas its size.

/** The elements the last snapshot numbered. */
let refs = new Map<number, Element>();

export function elementOf(ref: number): Element {
  const el = refs.get(ref);
  if (!el) { throw new Error(`There is no ref ${ref}: take a ui_snapshot first.`); }
  if (!el.isConnected) { throw new Error(`Ref ${ref} is gone from the page (it changed): take a new ui_snapshot.`); }
  return el;
}

export type Region = 'all' | 'editor' | 'editors' | 'sidebar' | 'panel' | 'auxiliarybar' | 'titlebar' | 'statusbar' | 'activitybar' | 'overlay';

/** The elements a region covers (several for the overlay). */
export function regionRoots(region: Region, doc: Document = document): Element[] {
  const one = (selector: string) => [...doc.querySelectorAll(selector)].slice(0, 1);
  const slots = [...doc.querySelectorAll('.workbench-body > .sidebar-slot')];
  const hasAux = !!doc.querySelector('.workbench-body > .auxiliarybar-sash');
  switch (region) {
    case 'editor': return one('.editor-group.active');
    case 'editors': return one('.editor-slot');
    case 'sidebar': return hasAux && slots.length === 1 ? [] : slots.slice(0, 1);
    case 'auxiliarybar': return hasAux ? slots.slice(-1) : [];
    case 'panel': return one('.panel-slot');
    case 'titlebar': return one('.titlebar');
    case 'statusbar': return one('.statusbar');
    case 'activitybar': return one('.activitybar');
    case 'overlay': return [...doc.querySelectorAll('.quick-input, .menu, .dialog-modal-block, .notification, .hover-card, [role="dialog"]')];
    default: return [doc.body];
  }
}

const INTERACTIVE_ROLES = new Set([
  'button', 'link', 'tab', 'option', 'menuitem', 'menuitemcheckbox', 'menuitemradio', 'treeitem', 'checkbox', 'radio',
  'switch', 'combobox', 'slider', 'spinbutton', 'textbox', 'searchbox',
]);
/** Class names of list rows a user clicks. */
const ROW_CLASS = /(^|[\s-])(row|item|save|entry)(\s|$)/;
const LANDMARK_ROLES = new Set(['dialog', 'menu', 'tablist', 'tree', 'listbox', 'list', 'table', 'grid', 'toolbar', 'navigation', 'region', 'alert', 'status', 'tabpanel']);

function visible(el: Element): boolean {
  if (el.getAttribute('aria-hidden') === 'true') { return false; }
  const check = (el as HTMLElement).checkVisibility;
  if (typeof check === 'function' && !check.call(el, { checkOpacity: false, checkVisibilityCSS: true } as never)) { return false; }
  return el.getClientRects().length > 0;
}

function interactive(el: Element): boolean {
  const tag = el.tagName;
  if (tag === 'BUTTON' || tag === 'SELECT' || tag === 'TEXTAREA' || tag === 'SUMMARY') { return true; }
  if (tag === 'INPUT') { return (el as HTMLInputElement).type !== 'hidden'; }
  if (tag === 'A' && el.hasAttribute('href')) { return true; }
  const role = el.getAttribute('role');
  if (role && INTERACTIVE_ROLES.has(role)) { return true; }
  if ((el as HTMLElement).isContentEditable && !el.parentElement?.isContentEditable) { return true; }
  const tabindex = el.getAttribute('tabindex');
  if (tabindex !== null && Number(tabindex) >= 0) { return true; }
  // Rows of lists and listings (Disassembly's lines, a card's saves) are clicked to select them, though only their
  // handlers say so.
  if (ROW_CLASS.test(el.className) && el.parentElement && el.parentElement.children.length > 1 && !el.matches('.cd-hex-row, .cd-hex-head')) { return true; }
  // React handlers leave no trace in the DOM; the pointer cursor is how a user tells what is clickable.
  const cursor = getComputedStyle(el).cursor;
  return cursor === 'pointer' && getComputedStyle(el.parentElement ?? el).cursor !== 'pointer';
}

/** Text directly inside the element (not in its children). */
function ownText(el: Element): string {
  let text = '';
  for (const n of el.childNodes) { if (n.nodeType === Node.TEXT_NODE) { text += n.textContent; } }
  return text.replace(/\s+/g, ' ').trim();
}

const clip = (s: string, n: number) => (s.length > n ? `${s.slice(0, n - 1)}…` : s);

/** A codicon's name ("search"), for buttons that are only an icon. */
function iconOf(el: Element): string | undefined {
  const icon = el.matches('.codicon') ? el : el.querySelector(':scope > .codicon, :scope > span > .codicon');
  const cls = icon && [...icon.classList].find(c => c.startsWith('codicon-') && c !== 'codicon-modifier-spin');
  return cls?.slice('codicon-'.length);
}

function nameOf(el: Element): string {
  const label = el.getAttribute('aria-label') || '';
  if (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA') {
    const input = el as HTMLInputElement;
    const labelled = input.id ? document.querySelector(`label[for="${CSS.escape(input.id)}"]`)?.textContent : input.closest('label')?.textContent;
    return clip((label || labelled || input.placeholder || '').replace(/\s+/g, ' ').trim(), 80);
  }
  const text = ((el as HTMLElement).innerText ?? el.textContent ?? '').replace(/\s+/g, ' ').trim();
  // A tooltip names what shows no text (an icon button); text a user reads comes first otherwise.
  const title = el.getAttribute('title') || '';
  return clip(label && text && !text.includes(label) ? `${label}: ${text}` : label || text || title, 100);
}

function roleOf(el: Element): string {
  const role = el.getAttribute('role');
  if (role) { return role; }
  switch (el.tagName) {
    case 'BUTTON': return 'button';
    case 'A': return 'link';
    case 'SELECT': return 'combobox';
    case 'TEXTAREA': return 'textbox';
    case 'INPUT': {
      const t = (el as HTMLInputElement).type;
      return t === 'checkbox' ? 'checkbox' : t === 'radio' ? 'radio' : t === 'range' ? 'slider' : t === 'button' || t === 'submit' ? 'button' : 'textbox';
    }
    case 'H1': case 'H2': case 'H3': case 'H4': return 'heading';
    case 'TABLE': return 'table';
    case 'TR': return 'row';
    case 'NAV': return 'navigation';
    case 'LABEL': return 'label';
    default: return interactive(el) ? 'clickable' : '';
  }
}

function states(el: Element): string[] {
  const out: string[] = [];
  const attr = (a: string) => el.getAttribute(a);
  if (attr('aria-selected') === 'true' || el.classList.contains('selected')) { out.push('selected'); }
  if (attr('aria-checked') === 'true' || (el as HTMLInputElement).checked || el.classList.contains('checked')) { out.push('checked'); }
  if (attr('aria-expanded') === 'true') { out.push('expanded'); }
  if (attr('aria-expanded') === 'false') { out.push('collapsed'); }
  if (attr('aria-current') && attr('aria-current') !== 'false') { out.push('current'); }
  if ((el as HTMLButtonElement).disabled || attr('aria-disabled') === 'true' || el.classList.contains('disabled')) { out.push('disabled'); }
  if (el.classList.contains('active')) { out.push('active'); }
  if (el === document.activeElement) { out.push('focused'); }
  return out;
}

function valueOf(el: Element): string | undefined {
  if (el.tagName === 'SELECT') {
    const s = el as HTMLSelectElement;
    return s.selectedOptions[0]?.text ?? s.value;
  }
  if (el.tagName === 'INPUT') {
    const t = (el as HTMLInputElement).type;
    return t === 'checkbox' || t === 'radio' ? undefined : (el as HTMLInputElement).value;
  }
  if (el.tagName === 'TEXTAREA') { return (el as HTMLTextAreaElement).value; }
  return undefined;
}

interface Out { lines: string[]; size: number; max: number; full: boolean; next: number }

function emit(out: Out, depth: number, text: string): void {
  if (out.full) { return; }
  const line = `${'  '.repeat(depth)}${text}`;
  if (out.size + line.length > out.max) { out.full = true; out.lines.push(`${'  '.repeat(depth)}… (cut at ${out.max} characters: snapshot a smaller region)`); return; }
  out.lines.push(line);
  out.size += line.length + 1;
}

function ref(out: Out, el: Element): string {
  const n = out.next++;
  refs.set(n, el);
  return `[ref ${n}]`;
}

function walk(el: Element, depth: number, out: Out): void {
  if (out.full || !visible(el)) { return; }
  const tag = el.tagName;
  if (tag === 'SCRIPT' || tag === 'STYLE' || tag === 'TEMPLATE' || tag === 'NOSCRIPT') { return; }

  // Things a user reads whole.
  if (el.classList.contains('monaco-editor')) {
    const lines = (el.querySelector('.view-lines') as HTMLElement | null)?.innerText ?? '';
    const input = el.querySelector('textarea');
    emit(out, depth, `code editor ${input ? ref(out, input) : ''}:`);
    for (const line of lines.split('\n').slice(0, 80)) { emit(out, depth + 1, `| ${line}`); }
    return;
  }
  if (el.classList.contains('xterm')) {
    const rows = ((el.querySelector('.xterm-rows') as HTMLElement | null)?.innerText ?? '').replace(/\n+$/, '').split('\n');
    const input = el.querySelector('textarea');
    emit(out, depth, `terminal ${input ? ref(out, input) : ''} (last lines):`);
    for (const line of rows.slice(-40)) { emit(out, depth + 1, `| ${line}`); }
    return;
  }
  if (tag === 'CANVAS') {
    const c = el as HTMLCanvasElement;
    emit(out, depth, `canvas ${c.clientWidth}x${c.clientHeight}${el.getAttribute('aria-label') ? ` "${el.getAttribute('aria-label')}"` : ''} ${ref(out, el)}`);
    return;
  }
  if (tag === 'IMG') {
    emit(out, depth, `image "${clip((el as HTMLImageElement).alt || el.getAttribute('title') || '', 60)}"`);
    return;
  }
  if (tag === 'TR' && !el.querySelector('button, input, select, a[href], [role], [tabindex]') && !interactive(el)) {
    const cells = [...el.children].filter(visible).map(c => ((c as HTMLElement).innerText ?? '').replace(/\s+/g, ' ').trim());
    if (cells.some(Boolean)) { emit(out, depth, `row: ${clip(cells.join(' | '), 300)}${states(el).length ? ` (${states(el).join(', ')})` : ''}`); }
    return;
  }

  const isInteractive = interactive(el);
  const role = roleOf(el);
  const inner = hasInteractive(el);
  if (isInteractive) {
    const st = states(el);
    const value = valueOf(el);
    const icon = iconOf(el);
    // A clickable area of many lines with nothing else to act on inside (Memory's hex rows): its lines.
    const lines = inner ? [] : textLines(el);
    if (lines.length > 1) {
      const label = el.getAttribute('aria-label') || el.getAttribute('title') || '';
      emit(out, depth, `${role === 'clickable' ? 'clickable area' : role}${label ? ` "${clip(label, 80)}"` : ''}${st.length ? ` (${st.join(', ')})` : ''} ${ref(out, el)}:`);
      for (const line of lines) { emit(out, depth + 1, clip(line, 300)); }
      return;
    }
    // A focusable list or pane holding many lines is a container: its name, then everything in it.
    if (inner && textLines(el).length > 1) {
      const label = el.getAttribute('aria-label') || el.getAttribute('title') || '';
      emit(out, depth, `${role === 'clickable' ? 'focusable area' : role}${label ? ` "${clip(label, 80)}"` : ''}${st.length ? ` (${st.join(', ')})` : ''} ${ref(out, el)}`);
      for (const c of el.children) { walk(c, depth + 1, out); }
      return;
    }
    const name = inner ? clip(el.getAttribute('aria-label') || lineText(el) || el.getAttribute('title') || '', 160) : nameOf(el);
    const options = el.tagName === 'SELECT'
      ? ` options: ${clip([...(el as HTMLSelectElement).options].map(o => o.text).join(' / '), 200)}` : '';
    emit(out, depth, `${role}${name ? ` "${name}"` : ''}${!name && icon ? ` (icon ${icon})` : ''}${value !== undefined ? ` = "${clip(value, 120)}"` : ''}${st.length ? ` (${st.join(', ')})` : ''} ${ref(out, el)}${options}`);
    // Inside a clickable row, only what can be acted on (its text is in the row's line).
    if (inner) { for (const c of el.children) { walkControls(c, depth + 1, out); } }
    return;
  }

  const landmark = (role && (LANDMARK_ROLES.has(role) || role === 'heading')) || el.matches('.pane-header, .panel-tabs');
  if (inner && !landmark && textLines(el).length === 1) {
    // One line with controls in it: the text outside them (if any), then the controls.
    const rest = lineText(el, true);
    if (rest) { emit(out, depth, clip(rest, 300)); }
    for (const c of el.children) { walkControls(c, rest ? depth + 1 : depth, out); }
    return;
  }
  if (!inner && !landmark) {
    // Text only: its lines, a row of cells on one line.
    for (const line of textLines(el)) { emit(out, depth, clip(line, 300)); }
    return;
  }
  const text = ownText(el);
  let childDepth = depth;
  if (landmark) {
    const label = el.getAttribute('aria-label') || '';
    emit(out, depth, `${role || 'section'}${label ? ` "${clip(label, 80)}"` : ''}${text ? ` "${clip(text, 120)}"` : ''}`);
    childDepth = depth + 1;
  } else if (text) {
    emit(out, depth, clip(text, 300));
  }
  for (const c of el.children) { walk(c, childDepth, out); }
}

const CONTROLS = 'button, input, select, textarea, a[href], summary, [role="button"], [role="tab"], [role="option"], [role="treeitem"], [role="menuitem"], [role="checkbox"], [role="link"], [tabindex], [contenteditable="true"], .monaco-editor, .xterm, canvas';

/** Whether anything inside can be acted on (by markup, or the pointer cursor a user goes by). */
function hasInteractive(el: Element): boolean {
  if (el.querySelector(CONTROLS)) { return true; }
  for (const c of el.querySelectorAll('*')) { if (getComputedStyle(c).cursor === 'pointer') { return true; } }
  return false;
}

/** Only the controls inside an element (a clickable row's breakpoint gutter, its target link). */
function walkControls(el: Element, depth: number, out: Out): void {
  if (out.full || !visible(el)) { return; }
  if (interactive(el) || el.matches('.monaco-editor, .xterm, canvas')) { walk(el, depth, out); return; }
  for (const c of el.children) { walkControls(c, depth, out); }
}

/** The text of an element on one line, its parts spaced as they read ("andi zero, zero, 0x8"). */
function lineText(el: Element, skipControls = false): string {
  return textLines(el, skipControls).join(' ').replace(/\s+([,)\]:])/g, '$1').replace(/([(\[])\s+/g, '$1').trim();
}

/** An element's text as lines: pieces laid out side by side join on one line, stacked ones are separate lines. */
function textLines(el: Element, skipControls = false): string[] {
  if (!visible(el)) { return []; }
  const kids = [...el.children].filter(k => visible(k) && !(skipControls && interactive(k)));
  if (!kids.length) {
    // Children skipped as controls leave only the element's own text.
    const t = (el.children.length ? ownText(el) : (el.textContent ?? '')).replace(/\s+/g, ' ').trim();
    return t ? [t] : [];
  }
  const own = ownText(el);
  const style = getComputedStyle(el);
  // A grid of several columns lays its children out side by side.
  const grid = style.display.includes('grid') && style.gridTemplateColumns.trim().split(/\s+/).length > 1;
  const row = (style.display.includes('flex') && !style.flexDirection.startsWith('column')) || style.display === 'table-row' || grid
    || kids.every(k => getComputedStyle(k).display.startsWith('inline'));
  const parts = kids.map(k => textLines(k, skipControls));
  // Side by side, each piece one line: one line. Panes side by side (each many lines) stay apart.
  if (row && parts.every(p => p.length <= 1)) {
    const line = [own, ...parts.map(p => p.join(' '))].filter(Boolean).join(' ').replace(/\s+([,)\]:])/g, '$1').trim();
    return line ? [line] : [];
  }
  return [...(own ? [own] : []), ...parts.flat()];
}

/** An outline of a region, numbering what can be acted on (the numbers replace the last snapshot's). */
export function snapshot(region: Region = 'all', maxChars = 20000): string {
  refs = new Map();
  const roots = regionRoots(region);
  if (!roots.length) { return `Nothing is showing in ${region}.`; }
  const out: Out = { lines: [], size: 0, max: Math.max(1000, Math.min(maxChars, 200_000)), full: false, next: 1 };
  for (const root of roots) { walk(root, 0, out); }
  return out.lines.join('\n') || `Nothing readable in ${region}.`;
}

/** A short description of an element, for answers ("button \"Compare\""). */
export function describe(el: Element | null): string {
  if (!el || el === document.body) { return 'nothing'; }
  const role = roleOf(el) || el.tagName.toLowerCase();
  const name = nameOf(el);
  return `${role}${name ? ` "${clip(name, 60)}"` : ''}`;
}
