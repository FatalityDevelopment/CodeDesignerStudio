// Windows file associations for console workspaces (.cdps2, .cdn64 …): double-clicking one opens it in Studio.
// Registered for the current user only (HKCU\Software\Classes, no administrator needed), each extension pointing at
// a ProgID of ours whose open command runs the launcher (open.ts). Removing takes back only what is ours: the
// extension's default value when it still names our ProgID, and the ProgID itself.

import { execFile } from 'node:child_process';
import { mkdir, readFile, writeFile } from 'node:fs/promises';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { userDataDir } from '../files.ts';

export interface Association {
  /** ".cdps2" */
  extension: string;
  /** "PlayStation 2 console workspace" */
  description: string;
}

const CLASSES = 'HKCU\\Software\\Classes';
const EXT = /^\.cd[a-z0-9]{1,16}$/;

export function progId(extension: string): string {
  return `CodeDesignerStudio${extension}`;
}

export const LAUNCHER = fileURLToPath(new URL('../open.ts', import.meta.url));
const PNG_ICON = fileURLToPath(new URL('../../../web/public/codedesigner-icon.png', import.meta.url));

/** The command Windows runs to open a file: this Node with the launcher. */
export function openCommand(node = process.execPath, launcher = LAUNCHER, port?: number): string {
  return `"${node}" "${launcher}"${port ? ` --port ${port}` : ''} "%1"`;
}

/** reg.exe calls that register one extension. */
export function registerCalls(a: Association, command: string, icon: string): string[][] {
  const id = progId(a.extension);
  return [
    ['add', `${CLASSES}\\${id}`, '/ve', '/d', a.description, '/f'],
    ['add', `${CLASSES}\\${id}`, '/v', 'FriendlyTypeName', '/d', a.description, '/f'],
    ['add', `${CLASSES}\\${id}\\DefaultIcon`, '/ve', '/d', icon, '/f'],
    ['add', `${CLASSES}\\${id}\\shell\\open\\command`, '/ve', '/d', command, '/f'],
    ['add', `${CLASSES}\\${a.extension}`, '/ve', '/d', id, '/f'],
    ['add', `${CLASSES}\\${a.extension}\\OpenWithProgids`, '/v', id, '/t', 'REG_NONE', '/f'],
  ];
}

function reg(args: string[]): Promise<string> {
  return new Promise((done, fail) => {
    execFile('reg.exe', args, { timeout: 10_000, windowsHide: true }, (err, stdout, stderr) => {
      if (err) { fail(new Error((stderr || err.message).trim())); } else { done(stdout); }
    });
  });
}

/** The default value of a key, or null. */
async function defaultValue(key: string): Promise<string | null> {
  try {
    const out = await reg(['query', key, '/ve']);
    const m = /\(Default\)\s+REG_\w+\s+(.*)/i.exec(out) ?? /^\s+\S.*REG_SZ\s+(.*)$/im.exec(out);
    return m ? m[1].trim() : null;
  } catch { return null; }
}

const recordFile = () => join(userDataDir(), 'associations.json');

async function recorded(): Promise<string[]> {
  try { return (JSON.parse(await readFile(recordFile(), 'utf8')) as { extensions: string[] }).extensions ?? []; } catch { return []; }
}

/** An .ico holding the PNG (Windows Vista and later read PNG entries), for the files' icon. */
export function icoFromPng(png: Buffer): Buffer {
  const width = png.readUInt32BE(16);
  const height = png.readUInt32BE(20);
  const header = Buffer.alloc(22);
  header.writeUInt16LE(0, 0);
  header.writeUInt16LE(1, 2); // icon
  header.writeUInt16LE(1, 4); // one image
  header.writeUInt8(width >= 256 ? 0 : width, 6);
  header.writeUInt8(height >= 256 ? 0 : height, 7);
  header.writeUInt16LE(1, 10); // planes
  header.writeUInt16LE(32, 12); // bits per pixel
  header.writeUInt32LE(png.length, 14);
  header.writeUInt32LE(22, 18);
  return Buffer.concat([header, png]);
}

async function iconPath(): Promise<string> {
  const dir = join(userDataDir(), 'icons');
  await mkdir(dir, { recursive: true });
  const path = join(dir, 'workspace.ico');
  await writeFile(path, icoFromPng(await readFile(PNG_ICON)));
  return path;
}

/** Which of our extensions Windows currently opens with Studio. */
export async function currentAssociations(): Promise<string[]> {
  if (process.platform !== 'win32') { return []; }
  const out: string[] = [];
  for (const ext of await recorded()) {
    if (await defaultValue(`${CLASSES}\\${ext}`) === progId(ext)) { out.push(ext); }
  }
  return out;
}

/**
 * Makes Windows open exactly these workspace types with Studio: registers the new ones (and refreshes the command,
 * in case Studio moved), removes ours that are no longer wanted.
 */
export async function setAssociations(wanted: Association[], port?: number): Promise<string[]> {
  if (process.platform !== 'win32') { throw new Error('File associations are for Windows.'); }
  const bad = wanted.find(a => !EXT.test(a.extension));
  if (bad) { throw new Error(`${bad.extension} is not a console workspace extension (.cd<console>).`); }
  const command = openCommand(process.execPath, LAUNCHER, port);
  const icon = wanted.length ? await iconPath() : '';
  for (const a of wanted) {
    for (const call of registerCalls(a, command, icon)) { await reg(call); }
  }
  const keep = new Set(wanted.map(a => a.extension));
  for (const ext of (await recorded()).filter(e => !keep.has(e))) { await removeAssociation(ext); }
  await mkdir(userDataDir(), { recursive: true });
  await writeFile(recordFile(), JSON.stringify({ extensions: [...keep].sort() }, null, 2));
  return currentAssociations();
}

async function removeAssociation(ext: string): Promise<void> {
  if (!EXT.test(ext)) { return; }
  const id = progId(ext);
  if (await defaultValue(`${CLASSES}\\${ext}`) === id) { await reg(['delete', `${CLASSES}\\${ext}`, '/ve', '/f']).catch(() => {}); }
  await reg(['delete', `${CLASSES}\\${ext}\\OpenWithProgids`, '/v', id, '/f']).catch(() => {});
  await reg(['delete', `${CLASSES}\\${id}`, '/f']).catch(() => {});
}
