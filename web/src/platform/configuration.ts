// Settings, as VS Code's configuration: features register their settings (a schema per key, grouped under a
// title), the user's values live in settings.json in the user data folder (JSON with comments), and every read
// falls back to the default when the user's value is missing or of the wrong kind. The Settings editor and the
// settings.json editor both edit that file; changes made in either apply at once.

import { signal } from '../base/signals';
import { toDisposable, type Disposable } from '../base/disposable';
import { parseJsonc, setJsoncProperty } from '../base/jsonc';
import { environment, fs, watchFolder, dirname } from './fileSystem';

export type SettingType = 'boolean' | 'number' | 'integer' | 'string' | 'array' | 'object';

export interface SettingSchema {
  type: SettingType;
  default: unknown;
  description: string;
  enum?: Array<string | number>;
  enumDescriptions?: string[];
  minimum?: number;
  maximum?: number;
  /** For arrays: the element type; objects list their fields, and the Settings editor shows them as a table. */
  items?: { type: 'string' | 'number' } | { type: 'object'; properties: Record<string, FieldSchema> };
  /** Position within its group; settings without one follow, by key. */
  order?: number;
  /** Shown in Commonly Used. */
  common?: boolean;
  /** A string setting holding a path: the Settings editor adds a Browse… button for a folder or a file. */
  path?: 'folder' | 'file';
  /** The name the Settings editor shows, instead of one made from the key. */
  title?: string;
  /**
   * Not a setting of its own: one entry of an object setting, shown as its own row ("console.emulatorPaths" →
   * "px86"). settings.json has only the object, so the row reads and writes that key of it.
   */
  storedIn?: { setting: string; key: string };
}

/** A field of the objects in a list setting: one column of its table in the Settings editor. */
export interface FieldSchema {
  /** `numbers`: a list of numbers, typed comma-separated. */
  type: 'string' | 'number' | 'boolean' | 'numbers';
  /** The column's heading; the field's name when absent. */
  title?: string;
  /** Show and accept numbers as hex (0x44). */
  hex?: boolean;
  /** Hex digits shown at least (8: 0x00100001, so each byte shows). */
  digits?: number;
  /** A new row's value. */
  default?: unknown;
  /** Shown on the column's heading. */
  description?: string;
}

export interface ConfigurationNode {
  /** The table of contents entry: 'editor', 'terminal', ... */
  id: string;
  title: string;
  order: number;
  properties: Record<string, SettingSchema>;
  /** The section it sits under in the table of contents (a console's pack, for the console's settings). */
  parent?: string;
  /** Shown under the section's heading. */
  description?: string;
}

const nodes = signal<ConfigurationNode[]>([]);
/** The user's settings as parsed from settings.json. */
export const userSettings = signal<Record<string, unknown>>({});
/** True once settings.json has been read (before that every setting reads as its default). */
export const settingsLoaded = signal(false);
/** Why settings.json could not be read, if it could not. */
export const settingsError = signal<string | null>(null);
let settingsPath: string | null = null;

export function registerConfiguration(node: ConfigurationNode): Disposable {
  nodes.update(list => [...list, node]);
  return toDisposable(() => nodes.update(list => list.filter(n => n !== node)));
}

export function configurationNodes(): ConfigurationNode[] {
  return [...nodes()].sort((a, b) => a.order - b.order);
}

export function settingSchema(key: string): SettingSchema | undefined {
  for (const node of nodes()) { if (key in node.properties && !node.properties[key].storedIn) { return node.properties[key]; } }
  return undefined;
}

/** Whether a value fits its schema (so a typo in settings.json falls back to the default instead of breaking). */
export function isValidSetting(schema: SettingSchema, value: unknown): boolean {
  switch (schema.type) {
    case 'boolean': return typeof value === 'boolean';
    case 'number':
    case 'integer':
      return typeof value === 'number' && Number.isFinite(value) && (schema.type === 'number' || Number.isInteger(value))
        && (schema.minimum === undefined || value >= schema.minimum) && (schema.maximum === undefined || value <= schema.maximum)
        && (!schema.enum || schema.enum.includes(value));
    case 'string': return typeof value === 'string' && (!schema.enum || schema.enum.includes(value));
    case 'array': {
      if (!Array.isArray(value)) { return false; }
      const items = schema.items;
      if (!items) { return true; }
      if (items.type === 'object') { return value.every(v => typeof v === 'object' && v !== null && !Array.isArray(v)); }
      return value.every(v => typeof v === items.type);
    }
    case 'object': return typeof value === 'object' && value !== null && !Array.isArray(value);
  }
}

/** A setting's value: the user's when valid, else the default. Reactive (reads signals). */
export function getSetting<T>(key: string): T {
  const schema = settingSchema(key);
  const value = userSettings()[key];
  if (!schema) { return value as T; }
  return (value !== undefined && isValidSetting(schema, value) ? value : schema.default) as T;
}

export function isModified(key: string): boolean {
  return userSettings()[key] !== undefined;
}

export async function userSettingsPath(): Promise<string> {
  settingsPath ??= (await environment()).settingsPath;
  return settingsPath;
}

async function readText(path: string): Promise<string> {
  return new TextDecoder().decode((await fs.read(path)).bytes);
}

/** Reloads settings.json; a malformed file keeps the last good values and reports the error. */
export async function reloadSettings(): Promise<void> {
  const path = await userSettingsPath();
  try {
    const parsed = parseJsonc(await readText(path));
    if (typeof parsed !== 'object' || parsed === null || Array.isArray(parsed)) { throw new Error('settings.json must hold an object'); }
    userSettings.set(parsed as Record<string, unknown>);
    settingsError.set(null);
  } catch (err) {
    settingsError.set(err instanceof Error ? err.message : String(err));
  }
}

// settings.json is rewritten one change at a time, so quick changes (two checkboxes) do not overwrite each other.
let writes: Promise<void> = Promise.resolve();
/** While our own changes are being saved, the file is behind the UI: its change events are ours, not news. */
let pendingWrites = 0;

/**
 * Sets a setting (undefined resets it to the default): at once for the UI, then in settings.json, keeping the rest
 * of the file's text. If the file cannot be written, the settings are reloaded from it.
 */
export function updateSetting(key: string, value: unknown): Promise<void> {
  const schema = settingSchema(key);
  // Writing the default is the same as resetting, as in VS Code's UI.
  const next = schema && JSON.stringify(value) === JSON.stringify(schema.default) ? undefined : value;
  userSettings.update(s => {
    const copy = { ...s };
    if (next === undefined) { delete copy[key]; } else { copy[key] = next; }
    return copy;
  });
  pendingWrites++;
  const write = writes.then(async () => {
    const path = await userSettingsPath();
    const text = setJsoncProperty(await readText(path), key, next);
    await fs.write(path, new TextEncoder().encode(text));
  }).finally(() => { pendingWrites--; });
  writes = write.catch(() => reloadSettings());
  return write;
}

let started = false;

/** Loads settings.json and follows changes to it (from its editor or outside the app). */
export async function startSettings(): Promise<void> {
  if (started) { return; }
  started = true;
  const path = await userSettingsPath();
  await reloadSettings();
  settingsLoaded.set(true);
  watchFolder(dirname(path), changes => {
    if (pendingWrites === 0 && changes.some(c => c.path.toLowerCase() === path.toLowerCase())) { void reloadSettings(); }
  });
}

function itemsJsonSchema(items: SettingSchema['items']): object | undefined {
  if (items?.type !== 'object') { return items; }
  const properties = Object.fromEntries(Object.entries(items.properties).map(([name, f]) => [name, {
    type: f.type === 'numbers' ? 'array' : f.type, ...(f.type === 'numbers' ? { items: { type: 'number' } } : {}),
    description: f.description,
  }]));
  return { type: 'object', properties };
}

/** A JSON schema of every registered setting, for completions and checks in settings.json. */
export function settingsJsonSchema(): object {
  const properties: Record<string, object> = {};
  for (const node of nodes()) {
    for (const [key, s] of Object.entries(node.properties)) {
      if (s.storedIn) { continue; }
      properties[key] = {
        type: s.type, default: s.default, description: s.description, enum: s.enum, enumDescriptions: s.enumDescriptions,
        minimum: s.minimum, maximum: s.maximum, items: itemsJsonSchema(s.items),
      };
    }
  }
  return { type: 'object', properties, additionalProperties: true };
}
