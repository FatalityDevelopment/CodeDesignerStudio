// The Settings editor, as VS Code's: search (with @modified), a table of contents, one row per setting with a
// control for its type, a blue bar on settings changed from their default, and a gear menu to reset or copy one.
// Everything writes to the user's settings.json, which "Open Settings (JSON)" opens in the text editor.

import { useEffect, useMemo, useRef, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { registerCommand } from '../../platform/commands';
import {
  configurationNodes, getSetting, isModified, isValidSetting, settingsError, updateSetting, userSettings,
  userSettingsPath, type SettingSchema,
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

async function write(key: string, value: unknown): Promise<void> {
  try { await updateSetting(key, value); }
  catch (err) { error(`Could not write settings.json: ${err instanceof Error ? err.message : String(err)}`); }
}

/** Text and number fields write after typing stops (as VS Code), or at once on Enter / leaving the field. */
function TextControl({ entry, numeric }: { entry: Entry; numeric: boolean }) {
  const current = getSetting<unknown>(entry.key);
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
    void write(entry.key, parsed.value);
  };
  const browse = async () => {
    const folders = entry.schema.path === 'folder';
    const picked = await showFileDialog({
      title: `${settingTitle(entry.key).name} (${folders ? 'a folder' : 'a file'})`, folders,
      defaultPath: value.trim() || undefined, key: `setting:${entry.key}`,
    });
    if (picked) { setValue(picked); void write(entry.key, picked); }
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
  const items = getSetting<Array<string | number>>(entry.key);
  const [adding, setAdding] = useState<string | null>(null);
  const numeric = entry.schema.items?.type === 'number';
  const add = () => {
    if (adding === null || !adding.trim()) { setAdding(null); return; }
    const item = numeric ? Number(adding) : adding.trim();
    if (numeric && Number.isNaN(item)) { return; }
    setAdding(null);
    void write(entry.key, [...items, item]);
  };
  return (
    <div className="setting-control setting-list">
      {items.map((item, i) => (
        <div key={`${item}-${i}`} className="setting-list-row">
          <span>{String(item)}</span>
          <button className="action" title="Remove Item" onClick={() => void write(entry.key, items.filter((_, j) => j !== i))}><Codicon name="close" /></button>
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
  const value = getSetting<unknown>(key);
  if (schema.type === 'boolean') {
    return (
      <label className="setting-checkbox">
        <input type="checkbox" checked={value === true} onChange={e => void write(key, e.target.checked)} />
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
            void write(key, picked);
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
    return <ObjectListControl items={value as Array<Record<string, unknown>>} fields={schema.items.properties} onChange={items => void write(key, items)} />;
  }
  if (schema.type === 'array') { return <ArrayControl entry={entry} />; }
  return <button className="link-button" onClick={() => void openSettingsJson()}>Edit in settings.json</button>;
}

function SettingRow({ entry }: { entry: Entry }) {
  const { category, name } = settingTitle(entry.key);
  const modified = isModified(entry.key);
  const raw = userSettings()[entry.key];
  const invalid = raw !== undefined && !isValidSetting(entry.schema, raw);
  return (
    <div className={`setting-row${modified ? ' modified' : ''}`} data-key={entry.key}>
      <div className="setting-title">
        <span className="setting-category">{category}:{' '}</span>
        <span className="setting-name">{name}</span>
        {modified && <span className="setting-modified-label">Modified</span>}
        <button className="action setting-gear" title="More Actions..."
          onClick={e => showContextMenu(e, [
            { label: 'Reset Setting', disabled: !modified, run: () => void write(entry.key, undefined) },
            null,
            { label: 'Copy Setting ID', run: () => void navigator.clipboard?.writeText(entry.key) },
            { label: 'Copy Setting as JSON', run: () => void navigator.clipboard?.writeText(`"${entry.key}": ${JSON.stringify(getSetting(entry.key))}`) },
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
  const parseProblem = settingsError();

  const shown = useMemo(() => {
    const modifiedOnly = /@modified\b/.test(query);
    const text = query.replace(/@modified\b/, '').trim();
    return entries.filter(e => {
      if (modifiedOnly && !isModified(e.key)) { return false; }
      if (text) {
        const t = settingTitle(e.key);
        return matchesQuery(`${e.key} ${t.category} ${t.name} ${e.schema.description} ${(e.schema.enum ?? []).join(' ')}`, text);
      }
      return section === 'common' ? !!e.schema.common : e.group === section;
    });
  }, [entries, query, section]);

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
          {nodes.map(n => (
            <button key={n.id} className={`settings-toc-item${!query && section === n.id ? ' active' : ''}`} onClick={() => { setQuery(''); setSection(n.id); }}>{n.title}</button>
          ))}
        </nav>
        <div className="settings-list" ref={list}>
          {!query && <h2 className="settings-group-title">{section === 'common' ? 'Commonly Used' : nodes.find(n => n.id === section)?.title}</h2>}
          {shown.map(e => <SettingRow key={e.key} entry={e} />)}
          {!shown.length && <p className="view-empty">No Settings Found</p>}
        </div>
      </div>
    </div>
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
