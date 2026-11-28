// JSON with comments, as VS Code's settings.json: parse it, and change one top-level property while keeping the
// rest of the text (comments, order, formatting) as the user wrote it.

/** Removes comments and trailing commas outside strings, so JSON.parse can read the rest. */
export function stripJsonc(text: string): string {
  let out = '';
  let i = 0;
  while (i < text.length) {
    const c = text[i];
    if (c === '"') {
      const end = stringEnd(text, i);
      out += text.slice(i, end);
      i = end;
    } else if (c === '/' && text[i + 1] === '/') {
      while (i < text.length && text[i] !== '\n') { i++; }
    } else if (c === '/' && text[i + 1] === '*') {
      const end = text.indexOf('*/', i + 2);
      i = end < 0 ? text.length : end + 2;
    } else if (c === ',' && (text[skip(text, i + 1)] === '}' || text[skip(text, i + 1)] === ']')) {
      // A trailing comma: dropped.
      i++;
    } else {
      out += c;
      i++;
    }
  }
  return out;
}

/** The index just after the string that starts at `start` (a quote). */
function stringEnd(text: string, start: number): number {
  let i = start + 1;
  while (i < text.length && text[i] !== '"') { i += text[i] === '\\' ? 2 : 1; }
  return Math.min(i + 1, text.length);
}

/** Parses JSONC; an empty or blank text is an empty object. Throws on malformed input. */
export function parseJsonc(text: string): unknown {
  const stripped = stripJsonc(text).trim();
  return stripped ? JSON.parse(stripped) : {};
}

interface Member { key: string; keyStart: number; valueStart: number; valueEnd: number }

/** Skips whitespace and comments from `i`. */
function skip(text: string, i: number): number {
  for (;;) {
    while (i < text.length && /\s/.test(text[i])) { i++; }
    if (text.startsWith('//', i)) { while (i < text.length && text[i] !== '\n') { i++; } continue; }
    if (text.startsWith('/*', i)) { const e = text.indexOf('*/', i + 2); i = e < 0 ? text.length : e + 2; continue; }
    return i;
  }
}

/** The index just after the value starting at `i` (strings, objects and arrays nested, comments inside skipped). */
function valueEnd(text: string, i: number): number {
  if (text[i] === '"') { return stringEnd(text, i); }
  if (text[i] === '{' || text[i] === '[') {
    let depth = 0;
    while (i < text.length) {
      i = skip(text, i);
      const c = text[i];
      if (c === '"') { i = stringEnd(text, i); continue; }
      if (c === '{' || c === '[') { depth++; } else if (c === '}' || c === ']') { depth--; if (depth === 0) { return i + 1; } }
      i++;
    }
    return i;
  }
  while (i < text.length && !/[\s,}\]/]/.test(text[i])) { i++; }
  return i;
}

interface ObjectShape { open: number; close: number; members: Member[] }

function topLevel(text: string): ObjectShape | null {
  let i = skip(text, 0);
  if (text[i] !== '{') { return null; }
  const open = i;
  const members: Member[] = [];
  i = skip(text, i + 1);
  while (i < text.length && text[i] !== '}') {
    if (text[i] === ',') { i = skip(text, i + 1); continue; }
    if (text[i] !== '"') { return null; }
    const keyStart = i;
    const keyEnd = stringEnd(text, i);
    const key = JSON.parse(text.slice(keyStart, keyEnd)) as string;
    i = skip(text, keyEnd);
    if (text[i] !== ':') { return null; }
    const valueStart = skip(text, i + 1);
    const end = valueEnd(text, valueStart);
    members.push({ key, keyStart, valueStart, valueEnd: end });
    i = skip(text, end);
  }
  return text[i] === '}' ? { open, close: i, members } : null;
}

function indentOf(text: string, shape: ObjectShape): string {
  const first = shape.members[0];
  if (!first) { return '    '; }
  const lineStart = text.lastIndexOf('\n', first.keyStart) + 1;
  const indent = text.slice(lineStart, first.keyStart);
  return /^\s*$/.test(indent) && indent ? indent : '    ';
}

/** `value` as JSON at an indentation, nested lines indented under the key. */
function format(value: unknown, indent: string): string {
  return JSON.stringify(value, null, indent.includes('\t') ? '\t' : indent.length).replace(/\n/g, `\n${indent}`);
}

/**
 * Sets (or with `undefined`, removes) a top-level property, changing only its own text. A text that is not an
 * object becomes `{ "key": value }`.
 */
export function setJsoncProperty(text: string, key: string, value: unknown): string {
  const shape = topLevel(text);
  if (!shape) {
    return value === undefined ? '{\n}\n' : `{\n    ${JSON.stringify(key)}: ${format(value, '    ')}\n}\n`;
  }
  const indent = indentOf(text, shape);
  const at = shape.members.findIndex(m => m.key === key);
  const member = shape.members[at];

  if (value === undefined) {
    if (!member) { return text; }
    if (at > 0) { return text.slice(0, shape.members[at - 1].valueEnd) + text.slice(member.valueEnd); }
    const next = shape.members[1];
    if (next) { return text.slice(0, member.keyStart) + text.slice(next.keyStart); }
    return `${text.slice(0, shape.open + 1)}\n${text.slice(shape.close)}`;
  }

  const json = format(value, indent);
  if (member) { return text.slice(0, member.valueStart) + json + text.slice(member.valueEnd); }
  const entry = `${JSON.stringify(key)}: ${json}`;
  const last = shape.members[shape.members.length - 1];
  if (!last) { return `${text.slice(0, shape.open + 1)}\n${indent}${entry}\n${text.slice(shape.close)}`; }
  // After the last value, or after its trailing comma if it has one.
  const after = skip(text, last.valueEnd);
  if (text[after] === ',') { return `${text.slice(0, after + 1)}\n${indent}${entry}${text.slice(after + 1)}`; }
  return `${text.slice(0, last.valueEnd)},\n${indent}${entry}${text.slice(last.valueEnd)}`;
}
