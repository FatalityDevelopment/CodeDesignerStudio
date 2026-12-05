// The Settings editor, as VS Code's: search (with @modified), a table of contents, one row per setting with a
// control for its type, a blue bar on settings changed from their default, and a gear menu to reset or copy one.
// Everything writes to the user's settings.json, which "Open Settings (JSON)" opens in the text editor.

import { useEffect, useMemo, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { registerCommand } from '../../platform/commands';
import {
  configurationNodes, getSetting, isModified, isValidSetting, settingsError, updateSetting, userSettings,
  userSettingsPath, type ConfigurationNode, type SettingSchema,
} from '../../platform/configuration';
import { registerEditorType, registerMenuItem } from '../../platform/contributions';
import { showContextMenu } from '../../platform/contextMenu';
import { registerKeybinding } from '../../platform/keybindings';
import { showFileDialog } from '../../platform/fileDialog';
import { error } from '../../platform/notifications';
import { matchesQuery } from '../../platform/quickInput';
import * as editors from '../../workbench/editorService';
import { openFile } from '../files/files';
import { ObjectListControl } from './objectList';

export const SETTINGS_EDITOR = 'workbench.settings';

function words(camel: string): string {
  const spaced = camel.replace(/([a-z0-9])([A-Z])/g, '$1 $2').replace(/[_-]/g, ' ');
  return spaced.replace(/\b\w/g, c => c.toUpperCase()).replace(/\bEol\b/, 'Eol');
}

/** VS Code's setting titles: `editor.minimap.enabled` → { category: 'Editor › Minimap', name: 'Enabled' }. */
export function settingTitle(key: string): { category: string; name: string } {
  const parts = key.split('.');
  return { category: parts.slice(0, -1).map(words).join(' › '), name: words(parts[parts.length - 1]) };
}

interface Entry { key: string; schema: SettingSchema; group: string; groupTitle: string }

function allEntries(): Entry[] {
  return configurationNodes().flatMap(node => Object.entries(node.properties)
    .sort(([ka, a], [kb, b]) => (a.order ?? 1e6) - (b.order ?? 1e6) || ka.localeCompare(kb))
    .map(([key, schema]) => ({ key, schema, group: node.id, groupTitle: node.title })));
}

/** A row's title: the schema's own name, else VS Code's from the key. */
function entryTitle(entry: Entry): { category: string; name: string } {
  const t = settingTitle(entry.key);
  return entry.schema.title ? { category: entry.groupTitle, name: entry.schema.title } : t;
}

const objectOf = (setting: string, values: Record<string, unknown>) => {
  const o = values[setting];
  return o && typeof o === 'object' && !Array.isArray(o) ? o as Record<string, unknown> : {};
};

/** A row's value: its setting's, or for an entry of an object setting, that entry's (the default when unset). */
function valueOf(entry: Entry): unknown {
  const s = entry.schema.storedIn;
  if (!s) { return getSetting<unknown>(entry.key); }
  return objectOf(s.setting, { [s.setting]: getSetting<unknown>(s.setting) })[s.key] ?? entry.schema.default;
}

/** What settings.json has for a row (undefined when it is not set there). */
function rawOf(entry: Entry): unknown {
  const s = entry.schema.storedIn;
  return s ? objectOf(s.setting, userSettings())[s.key] : userSettings()[entry.key];
}

function entryModified(entry: Entry): boolean {
  return entry.schema.storedIn ? rawOf(entry) !== undefined : isModified(entry.key);
}

async function write(key: string, value: unknown): Promise<void> {
  try { await updateSetting(key, value); }
  catch (err) { error(`Could not write settings.json: ${err instanceof Error ? err.message : String(err)}`); }
}

/** Writes a row: its setting, or its key of the object setting (removed when emptied, and the object when empty). */
async function writeEntry(entry: Entry, value: unknown): Promise<void> {
  const s = entry.schema.storedIn;
  if (!s) { await write(entry.key, value); return; }
  const object = { ...objectOf(s.setting, userSettings()) };
  if (value === undefined || value === '' || value === entry.schema.default) { delete object[s.key]; } else { object[s.key] = value; }
  await write(s.setting, Object.keys(object).length ? object : undefined);
}

/** The table of contents as a tree: sections under their parent (one that is registered), in order. */
export function sectionTree(nodes: ConfigurationNode[]): Array<{ node: ConfigurationNode; depth: number }> {
  const ids = new Set(nodes.map(n => n.id));
  const children = (parent: string | undefined) => nodes.filter(n => (n.parent && ids.has(n.parent) ? n.parent : undefined) === parent);
  const out: Array<{ node: ConfigurationNode; depth: number }> = [];
  const walk = (parent: string | undefined, depth: number, seen: Set<string>) => {
    for (const node of children(parent)) {
      if (seen.has(node.id)) { continue; }
      out.push({ node, depth });
      walk(node.id, depth + 1, new Set([...seen, node.id]));
    }
  };
  walk(undefined, 0, new Set());
  return out;
}

/** A section's id and every section under it. */
function sectionAndBelow(tree: ReturnType<typeof sectionTree>, id: string): string[] {
  const at = tree.findIndex(t => t.node.id === id);
  if (at < 0) { return [id]; }
  const ids = [id];
  for (let i = at + 1; i < tree.length && tree[i].depth > tree[at].depth; i++) { ids.push(tree[i].node.id); }
  return ids;
}

/** Text and number fields write after typing stops (as VS Code), or at once on Enter / leaving the field. */
function TextControl({ entry, numeric }: { entry: Entry; numeric: boolean }) {
  const current = valueOf(entry);
  const [value, setValue] = useState(String(current ?? ''));
  useEffect(() => { setValue(String(current ?? '')); }, [current]);
  const parse = (text: string): { value?: unknown; problem?: string } => {
    if (!numeric) { return { value: text }; }
    if (!/^\s*-?\d+(\.\d+)?\s*$/.test(text)) { return { problem: 'Value must be a number.' }; }
    const n = Number(text);
    if (entry.schema.type === 'integer' && !Number.isInteger(n)) { return { problem: 'Value must be an integer.' }; }
    if (entry.schema.minimum !== undefined && n < entry.schema.minimum) { return { problem: `Value must be greater than or equal to ${entry.schema.minimum}.` }; }
    if (entry.schema.maximum !== undefined && n > entry.schema.maximum) { return { problem: `Value must be less than or equal to ${entry.schema.maximum}.` }; }
    return { value: n };
  };
  const parsed = parse(value);
  const commit = () => {
    if (parsed.problem || JSON.stringify(parsed.value) === JSON.stringify(current)) { return; }
    void writeEntry(entry, parsed.value);
  };
  const browse = async () => {
    const folders = entry.schema.path === 'folder';
    const picked = await showFileDialog({
      title: `${entryTitle(entry).name} (${folders ? 'a folder' : 'a file'})`, folders,
      defaultPath: value.trim() || undefined, key: `setting:${entry.key}`,
    });
    if (picked) { setValue(picked); void writeEntry(entry, picked); }
  };
  // Half a second after typing stops.
  useEffect(() => {
    const timer = setTimeout(commit, 500);
    return () => clearTimeout(timer);
    // commit reads this render's value; it is re-made whenever the value changes.
  }, [value]);
  return (
    <div className="setting-control">
      <div className="setting-input-row">
        <input className={`input setting-input${numeric ? ' numeric' : ''}${parsed.problem ? ' invalid' : ''}`} value={value} spellCheck={false}
          aria-label={entry.key}
          onChange={e => setValue(e.target.value)}
          onBlur={commit}
          onKeyDown={e => { if (e.key === 'Enter') { commit(); } }} />
        {entry.schema.path && <button className="button secondary" onClick={() => void browse()}>Browse…</button>}
      </div>
      {parsed.problem && <div className="setting-problem">{parsed.problem}</div>}
    </div>
  );
}

function ArrayControl({ entry }: { entry: Entry }) {
  const items = (valueOf(entry) ?? []) as Array<string | number>;
  const [adding, setAdding] = useState<string | null>(null);
  const numeric = entry.schema.items?.type === 'number';
  const add = () => {
    if (adding === null || !adding.trim()) { setAdding(null); return; }
    const item = numeric ? Number(adding) : adding.trim();
    if (numeric && Number.isNaN(item)) { return; }
    setAdding(null);
    void writeEntry(entry, [...items, item]);
  };
  return (
    <div className="setting-control setting-list">
      {items.map((item, i) => (
        <div key={`${item}-${i}`} className="setting-list-row">
          <span>{String(item)}</span>
          <button className="action" title="Remove Item" onClick={() => void writeEntry(entry, items.filter((_, j) => j !== i))}><Codicon name="close" /></button>
        </div>
      ))}
      {adding !== null
        ? <input className="input setting-input" autoFocus value={adding} placeholder={numeric ? 'Number' : 'Item'}
            onChange={e => setAdding(e.target.value)} onBlur={add}
            onKeyDown={e => { if (e.key === 'Enter') { add(); } if (e.key === 'Escape') { setAdding(null); } }} />
        : <button className="button" onClick={() => setAdding('')}>Add Item</button>}
    </div>
  );
}

function Control({ entry }: { entry: Entry }) {
  const { schema, key } = entry;
  const value = valueOf(entry);
  if (schema.type === 'boolean') {
    return (
      <label className="setting-checkbox">
        <input type="checkbox" checked={value === true} onChange={e => void writeEntry(entry, e.target.checked)} />
        <span>{schema.description}</span>
      </label>
    );
  }
  if (schema.enum) {
    const at = schema.enum.indexOf(value as string | number);
    return (
      <div className="setting-control">
        <select className="select setting-select" value={String(value)} aria-label={key}
          onChange={e => {
            const picked = schema.enum!.find(v => String(v) === e.target.value);
            void writeEntry(entry, picked);
          }}>
          {schema.enum.map(v => <option key={String(v)} value={String(v)}>{JSON.stringify(v).replace(/^"|"$/g, '')}</option>)}
        </select>
        {schema.enumDescriptions?.[at] && <div className="setting-enum-description">{schema.enumDescriptions[at]}</div>}
      </div>
    );
  }
  if (schema.type === 'number' || schema.type === 'integer') { return <TextControl entry={entry} numeric />; }
  if (schema.type === 'string') { return <TextControl entry={entry} numeric={false} />; }
  if (schema.type === 'array' && schema.items?.type === 'object') {
    return <ObjectListControl items={value as Array<Record<string, unknown>>} fields={schema.items.properties} onChange={items => void writeEntry(entry, items)} />;
  }
  if (schema.type === 'array') { return <ArrayControl entry={entry} />; }
  return <button className="link-button" onClick={() => void openSettingsJson()}>Edit in settings.json</button>;
}

function SettingRow({ entry }: { entry: Entry }) {
  const { category, name } = entryTitle(entry);
  const modified = entryModified(entry);
  const raw = rawOf(entry);
  const invalid = raw !== undefined && !isValidSetting(entry.schema, raw);
  return (
    <div className={`setting-row${modified ? ' modified' : ''}`} data-key={entry.key}>
      <div className="setting-title">
        <span className="setting-category">{category}:{' '}</span>
        <span className="setting-name">{name}</span>
        {modified && <span className="setting-modified-label">Modified</span>}
        <button className="action setting-gear" title="More Actions..."
          onClick={e => showContextMenu(e, [
            { label: 'Reset Setting', disabled: !modified, run: () => void writeEntry(entry, undefined) },
            null,
            { label: 'Copy Setting ID', run: () => void navigator.clipboard?.writeText(entry.schema.storedIn?.setting ?? entry.key) },
            { label: 'Copy Setting as JSON', run: () => void navigator.clipboard?.writeText(entry.schema.storedIn
              ? `"${entry.schema.storedIn.setting}": ${JSON.stringify({ [entry.schema.storedIn.key]: valueOf(entry) })}`
              : `"${entry.key}": ${JSON.stringify(getSetting(entry.key))}`) },
          ])}>
          <Codicon name="gear" />
        </button>
      </div>
      {entry.schema.type !== 'boolean' && <div className="setting-description">{entry.schema.description}</div>}
      {invalid && <div className="setting-problem">settings.json has {JSON.stringify(raw)} here, which is not valid; the default is used.</div>}
      <Control entry={entry} />
    </div>
  );
}

function SettingsEditor() {
  const [query, setQuery] = useState('');
  const [section, setSection] = useState<string>('common');
  const list = useRef<HTMLDivElement>(null);
  const entries = allEntries();
  const nodes = configurationNodes();
  const tree = useMemo(() => sectionTree(nodes), [nodes]);
  const parseProblem = settingsError();

  const shown = useMemo(() => {
    const modifiedOnly = /@modified\b/.test(query);
    const text = query.replace(/@modified\b/, '').trim();
    const groups = section === 'common' ? [] : sectionAndBelow(tree, section);
    // One row per setting when searching (PX86's path is in every console it runs); a section shows its own.
    const seen = new Set<string>();
    return entries.filter(e => {
      if (modifiedOnly && !entryModified(e)) { return false; }
      if (text || modifiedOnly) {
        const id = e.schema.storedIn ? `${e.schema.storedIn.setting}/${e.schema.storedIn.key}` : e.key;
        if (seen.has(id)) { return false; }
        const t = entryTitle(e);
        const hit = !text || matchesQuery(`${e.key} ${e.groupTitle} ${t.category} ${t.name} ${e.schema.description} ${(e.schema.enum ?? []).join(' ')}`, text);
        if (hit) { seen.add(id); }
        return hit;
      }
      return section === 'common' ? !!e.schema.common : groups.includes(e.group);
    }).sort((a, b) => (groups.length ? groups.indexOf(a.group) - groups.indexOf(b.group) : 0));
  }, [entries, query, section, tree]);

  useEffect(() => { list.current?.scrollTo({ top: 0 }); }, [section, query]);

  return (
    <div className="settings-editor">
      <div className="settings-header">
        <div className="settings-search">
          <Codicon name="search" />
          <input className="input" placeholder="Search settings" value={query} onChange={e => setQuery(e.target.value)} autoFocus spellCheck={false} aria-label="Search settings" />
          {query && <span className="settings-count">{shown.length} Setting{shown.length === 1 ? '' : 's'} Found</span>}
          <button className="action" title="Filter: show modified settings" onClick={() => setQuery(q => (q.includes('@modified') ? q.replace('@modified', '').trim() : `@modified ${q}`.trim()))}>
            <Codicon name="filter" />
          </button>
        </div>
        <div className="settings-tabs">
          <span className="settings-tab active">User</span>
          <button className="action" title="Open Settings (JSON)" onClick={() => void openSettingsJson()}><Codicon name="go-to-file" /></button>
        </div>
        {parseProblem && (
          <div className="settings-banner">
            <Codicon name="warning" /> settings.json could not be read ({parseProblem}); the last good settings are in use.
            <button className="link-button" onClick={() => void openSettingsJson()}>Open settings.json</button>
          </div>
        )}
      </div>
      <div className="settings-body">
        <nav className="settings-toc" aria-label="Settings sections">
          <button className={`settings-toc-item${!query && section === 'common' ? ' active' : ''}`} onClick={() => { setQuery(''); setSection('common'); }}>Commonly Used</button>
          {tree.map(({ node: n, depth }) => (
            <button key={n.id} className={`settings-toc-item${!query && section === n.id ? ' active' : ''}`} title={n.title} style={depth ? { paddingLeft: `${8 + depth * 12}px` } : undefined}
              onClick={() => { setQuery(''); setSection(n.id); }}>{n.title}</button>
          ))}
        </nav>
        <div className="settings-list" ref={list}>
          {!query && <h2 className="settings-group-title">{section === 'common' ? 'Commonly Used' : nodes.find(n => n.id === section)?.title}</h2>}
          {!query && section !== 'common' && nodes.find(n => n.id === section)?.description && (
            <p className="settings-group-description">{nodes.find(n => n.id === section)!.description}</p>
          )}
          {shown.map((e, i) => (
            <SectionRow key={`${e.group}:${e.key}`} entry={e} heading={!query && section !== 'common' && e.group !== section && shown[i - 1]?.group !== e.group
              ? nodes.find(n => n.id === e.group) : undefined} />
          ))}
          {!shown.length && <p className="view-empty">No Settings Found</p>}
        </div>
      </div>
    </div>
  );
}

/** A row, after its section's heading where a section under the one shown begins. */
function SectionRow({ entry, heading }: { entry: Entry; heading?: ConfigurationNode }) {
  return (
    <>
      {heading && <h3 className="settings-subgroup-title">{heading.title}</h3>}
      {heading?.description && <p className="settings-group-description">{heading.description}</p>}
      <SettingRow entry={entry} />
    </>
  );
}

export async function openSettingsJson(): Promise<void> {
  openFile(await userSettingsPath(), { pinned: true });
}

export function activateSettingsEditor(): void {
  registerEditorType({ typeId: SETTINGS_EDITOR, render: () => <SettingsEditor /> });
  registerCommand({
    id: 'workbench.action.openSettings', title: 'Open Settings (UI)', category: 'Preferences',
    run: () => editors.openEditor({ typeId: SETTINGS_EDITOR, resource: 'settings', title: 'Settings', icon: 'settings-gear' }),
  });
  registerCommand({ id: 'workbench.action.openSettingsJson', title: 'Open User Settings (JSON)', category: 'Preferences', run: openSettingsJson });
  registerKeybinding({ key: 'ctrl+,', command: 'workbench.action.openSettings' });
  registerMenuItem({ menu: 'file', group: '7_preferences', order: 1, command: 'workbench.action.openSettings', title: 'Settings' });
  registerMenuItem({ menu: 'file', group: '7_preferences', order: 2, command: 'workbench.action.openGlobalKeybindings', title: 'Keyboard Shortcuts' });
}
