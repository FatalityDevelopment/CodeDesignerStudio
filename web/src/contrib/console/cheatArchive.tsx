// The Cheat Archive: folders of old cheat text files (the CheatCodeArchive's databases, anyone's .txt collections),
// browsed as a library rather than one game's lists. Each folder's subfolders are its databases (MEMORY-PS2-
// CODEBREAKER, MEMORY-PS2-GSHI-DB…); every file is a game, named and matched to its cover by the serial in its name
// or header. A file opens as its folders of cheats (credits, codes) to pick from (Add to Cheat List puts them in the
// running game's cheat list, Copy copies their codes) or as text to edit and save in its own format.

import { useEffect, useMemo, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { signal } from '../../base/signals';
import { getSetting, updateSetting } from '../../platform/configuration';
import { showFileDialog } from '../../platform/fileDialog';
import { basename, fs, joinPath, type FileEntry } from '../../platform/fileSystem';
import { gameBySerial, normalizeSerial, serialIn } from '../../platform/gameInfo';
import { error as showError, info, warn } from '../../platform/notifications';
import { showInputBox } from '../../platform/quickInput';
import * as editors from '../../workbench/editorService';
import { addCheats } from './cheatLists';
import { showCheatManager } from './cheatManager';
import { describeFile, headerFields, parseArchive, type ArchiveCheat, type ArchiveDoc } from './cheatArchiveModel';
import { description, status } from './consoleService';
import { GameCover } from './gameCover';
import { VirtualList } from './virtualList';

export const CHEAT_ARCHIVE = 'console.cheatArchive';
export const ARCHIVE_SETTING = 'cheats.archiveFolders';
const TEXT_FILE = /\.(txt|cht|cmp|cb|pnach)$/i;

const query = signal('');

/** Opens the archive, searching for `search` (a serial or title) when given. */
export function showCheatArchive(search?: string): void {
  if (search !== undefined) { query.set(search); }
  editors.openEditor({ typeId: CHEAT_ARCHIVE, resource: 'console-cheat-archive', title: 'Cheat Archive', icon: 'library' });
}

interface ArchiveFile {
  path: string;
  name: string;
  /** The subfolder it is in ("MEMORY-PS2-CODEBREAKER"), or the folder's own name. */
  database: string;
  title: string;
  /** Normalized serial, when the name has one. */
  serial?: string;
}

async function indexFolder(folder: string): Promise<ArchiveFile[]> {
  const out: ArchiveFile[] = [];
  const add = (e: FileEntry, database: string) => {
    if (e.type !== 'file' || !TEXT_FILE.test(e.name) || /^DBCFG\.txt$/i.test(e.name)) { return; }
    const d = describeFile(e.name);
    out.push({ path: e.path, name: e.name, database, title: d.title, serial: d.serial ? normalizeSerial(d.serial) : serialIn(e.name) });
  };
  const top = await fs.list(folder);
  for (const e of top) { add(e, basename(folder)); }
  // One level of databases below (the CheatCodeArchive's Database folder holds one per cheat device).
  await Promise.all(top.filter(e => e.type === 'directory').map(async dir => {
    try { for (const e of await fs.list(dir.path)) { add(e, dir.name); } } catch { /* unreadable: skipped */ }
  }));
  return out;
}

/** Codes for the cheat manager: archive code lines as they are (raw pairs; anything else is CDS to fix there). */
function asManagerCheats(cheats: Array<{ cheat: ArchiveCheat; folder: string }>) {
  return cheats.map(({ cheat, folder }) => ({
    name: cheat.name,
    ...(folder ? { section: folder } : {}),
    enabled: false,
    source: cheat.codes.join('\n'),
    ...(cheat.credits.length || cheat.notes.length ? { notes: [...cheat.notes, ...cheat.credits.map(c => `Credit: ${c}`)].join('\n') } : {}),
  }));
}

function CheatArchive() {
  const folders = getSetting<string[]>(ARCHIVE_SETTING) ?? [];
  const [files, setFiles] = useState<ArchiveFile[] | null>(null);
  const [database, setDatabase] = useState('');
  const [selected, setSelected] = useState<string | null>(null);
  const [doc, setDoc] = useState<ArchiveDoc | null>(null);
  const [text, setText] = useState('');
  const [savedText, setSavedText] = useState('');
  const [mode, setMode] = useState<'cheats' | 'text'>('cheats');
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [collapsed, setCollapsed] = useState<Set<string>>(new Set());
  const search = query();
  const running = status().state === 'connected' ? description() : undefined;
  const consoleId = running?.system.id ?? 'ps2';

  /** A serial to show a cover for: only PS2 games' (the archive also holds other consoles' files). */
  const ps2Serial = (serial: string | undefined) => (gameBySerial('ps2', serial) ? serial : undefined);

  const reindex = async () => {
    setFiles(null);
    const all: ArchiveFile[] = [];
    for (const folder of folders) {
      try { all.push(...await indexFolder(folder)); } catch (err) { warn(`${folder}: ${(err as Error).message}`); }
    }
    all.sort((a, b) => a.title.localeCompare(b.title) || a.database.localeCompare(b.database));
    setFiles(all);
  };
  useEffect(() => { void reindex(); }, [folders.join('\n')]);

  const databases = useMemo(() => [...new Set((files ?? []).map(f => f.database))].sort(), [files]);
  const shown = useMemo(() => {
    const q = search.trim().toLowerCase();
    const qSerial = q ? normalizeSerial(q).toLowerCase() : '';
    return (files ?? []).filter(f => (!database || f.database === database)
      && (!q || f.title.toLowerCase().includes(q) || f.name.toLowerCase().includes(q) || (f.serial ?? '').toLowerCase() === qSerial));
  }, [files, database, search]);
  const current = (files ?? []).find(f => f.path === selected) ?? shown[0];

  const open = async (file: ArchiveFile | undefined) => {
    setPicked(new Set());
    if (!file) { setDoc(null); return; }
    try {
      const body = new TextDecoder().decode((await fs.read(file.path)).bytes);
      setText(body);
      setSavedText(body);
      setDoc(parseArchive(body));
    } catch (err) { showError(`${file.name}: ${(err as Error).message}`); setDoc(null); }
  };
  useEffect(() => { void open(current); }, [current?.path]);

  const dirty = text !== savedText;
  const save = async () => {
    if (!current) { return; }
    try {
      await fs.write(current.path, new TextEncoder().encode(text));
      setSavedText(text);
      setDoc(parseArchive(text));
      info(`Saved ${current.name}.`);
    } catch (err) { showError(`Saving ${current.name}: ${(err as Error).message}`); }
  };

  const addFolder = async () => {
    const folder = await showFileDialog({ title: 'A folder of cheat text files (or the CheatCodeArchive\'s Database folder)', folders: true, key: 'cheatArchive' });
    if (folder && !folders.includes(folder)) { await updateSetting(ARCHIVE_SETTING, [...folders, folder]); }
  };
  const removeFolder = async (folder: string) => {
    await updateSetting(ARCHIVE_SETTING, folders.filter(f => f !== folder));
  };

  const newFile = async () => {
    const target = folders[0];
    if (!target) { await addFolder(); return; }
    const where = database ? joinPath(target, database) : target;
    const title = await showInputBox({ title: 'New cheat file', placeholder: 'Game title - SLUS_123.45', value: running?.game?.serial ? `${gameBySerial(consoleId, running.game.serial)?.title ?? 'Game'} - ${running.game.serial}` : '' });
    if (!title) { return; }
    const path = joinPath(where, `${title.replace(/[<>:"/\\|?*]/g, '_')}.CMP.txt`);
    const serial = serialIn(title);
    const header = [`^2 = GameID: ${serial ?? ''}`, `^3 = NAME: ${title.replace(/\s+-\s+[A-Z]{4}[-_]\d{3}\.?\d{2}$/i, '')}`];
    try {
      await fs.write(path, new TextEncoder().encode(`${header.join('\n')}\n`), { create: true, overwrite: false });
      await reindex();
      setSelected(path);
      setMode('text');
    } catch (err) { showError(`${basename(path)}: ${(err as Error).message}`); }
  };

  const all = doc ? doc.folders.flatMap((f, fi) => f.cheats.map((cheat, ci) => ({ key: `${fi}/${ci}`, cheat, folder: f.name }))) : [];
  const chosen = all.filter(c => picked.has(c.key));
  const toggle = (key: string) => setPicked(p => { const n = new Set(p); if (n.has(key)) { n.delete(key); } else { n.add(key); } return n; });
  const codesOf = (list: typeof all) => list.map(c => `${c.cheat.name}\n${c.cheat.codes.join('\n')}`).join('\n\n');

  const addToList = () => {
    if (!running) { warn('Start the game first: its cheat list is where the cheats go.'); return; }
    addCheats(asManagerCheats(chosen.length ? chosen : all));
    info(`Added ${chosen.length || all.length} cheats to the cheat list (off until you turn them on).`);
    showCheatManager();
  };

  if (!folders.length) {
    return (
      <div className="editor-message">
        <p>The Cheat Archive shows folders of cheat text files: the CheatCodeArchive's <code>Database</code> folder (its CodeBreaker, GameShark, Xploder and CMP databases), or your own .txt collections.</p>
        <button className="button" onClick={() => void addFolder()}><Codicon name="folder-opened" /> Add Folder…</button>
      </div>
    );
  }

  const fields = doc ? headerFields(doc) : {};
  const serial = current?.serial ?? (fields.gameid ? normalizeSerial(fields.gameid) : undefined);
  const known = gameBySerial('ps2', serial);
  const isRunning = !!serial && !!running?.game?.serial && normalizeSerial(running.game.serial) === serial;
  return (
    <div className="archive">
      <div className="archive-header">
        <h1>Cheat Archive</h1>
        <span className="muted">{files ? `${files.length.toLocaleString()} files in ${databases.length} ${databases.length === 1 ? 'folder' : 'folders'}` : 'Reading the folders…'}</span>
        <span className="spacer" />
        {folders.map(f => (
          <span key={f} className="archive-folder" title={f}><Codicon name="folder" /> {basename(f)}
            <button className="action" title="Remove from the archive (the files stay)" onClick={() => void removeFolder(f)}><Codicon name="close" /></button>
          </span>
        ))}
        <button className="button secondary" onClick={() => void addFolder()}><Codicon name="add" /> Folder…</button>
        <button className="button secondary" onClick={() => void newFile()}><Codicon name="new-file" /> New File…</button>
        <button className="button secondary" title="Read the folders again" onClick={() => void reindex()}><Codicon name="refresh" /></button>
      </div>
      <div className="archive-body">
        <div className="archive-list-pane">
          <div className="compat-filters">
            <input className="input" placeholder="Search games and serials" value={search} onChange={e => query.set(e.target.value)} />
            <select className="select" value={database} onChange={e => setDatabase(e.target.value)} aria-label="Database">
              <option value="">All databases</option>
              {databases.map(d => <option key={d} value={d}>{d}</option>)}
            </select>
          </div>
          {running?.game?.serial && (
            <button className="link-button archive-running" onClick={() => query.set(normalizeSerial(running.game!.serial))}>
              <Codicon name="target" /> The running game ({running.game.serial})
            </button>
          )}
          {!files ? <div className="editor-loading" /> : (
            <VirtualList className="compat-list" rowHeight={52} items={shown} selectedIndex={shown.findIndex(f => f.path === current?.path)} render={f => (
              <div className={`compat-row${f.path === current?.path ? ' selected' : ''}`} role="option" aria-selected={f.path === current?.path} onClick={() => setSelected(f.path)}>
                <GameCover console="ps2" serial={ps2Serial(f.serial)} title={f.title} className="tiny" />
                <div className="compat-row-text">
                  <div className="compat-row-title">{f.title}</div>
                  <div className="muted compat-row-sub">{f.database}{f.serial ? ` · ${f.serial}` : ''}</div>
                </div>
              </div>
            )} />
          )}
          {files && !shown.length && <p className="muted compat-none">No files match.</p>}
        </div>
        {current && (
          <div className="archive-detail">
            <div className="archive-game">
              <GameCover console="ps2" serial={known ? serial : undefined} title={known?.title ?? current.title} className="medium" />
              <div className="cd-game-text">
                <h2>{fields.name || known?.title || current.title}</h2>
                <div className="cd-badges">
                  {serial && <span className="cd-badge">{serial}</span>}
                  {known?.region && <span className="cd-badge">{known.region}</span>}
                  <span className="cd-badge">{current.database}</span>
                  {doc && <span className="cd-badge">{doc.format === 'cmp' ? 'CMP' : doc.format === 'cd' ? 'Code Designer' : 'text'}</span>}
                  {isRunning && <span className="cd-badge live">Running now</span>}
                </div>
                <div className="muted archive-path" title={current.path}>{current.path}</div>
              </div>
            </div>
            <div className="cd-toolbar">
              <span className="ctl-seg">
                <button className={`cd-tool${mode === 'cheats' ? ' active' : ''}`} onClick={() => { if (dirty) { setDoc(parseArchive(text)); } setMode('cheats'); }}><Codicon name="list-tree" /><span>Cheats</span></button>
                <button className={`cd-tool${mode === 'text' ? ' active' : ''}`} onClick={() => setMode('text')}><Codicon name="edit" /><span>Text{dirty ? ' •' : ''}</span></button>
              </span>
              <span className="spacer" />
              {mode === 'cheats' ? (
                <>
                  <span className="muted">{chosen.length ? `${chosen.length} of ${all.length} picked` : `${all.length} cheats`}</span>
                  <button className="cd-tool" disabled={!all.length} onClick={() => setPicked(chosen.length === all.length ? new Set() : new Set(all.map(c => c.key)))}><Codicon name="check-all" /><span>{chosen.length === all.length && all.length ? 'None' : 'All'}</span></button>
                  <button className="cd-tool" disabled={!all.length} title={chosen.length ? 'Copy the picked cheats' : 'Copy every cheat'} onClick={() => void navigator.clipboard.writeText(codesOf(chosen.length ? chosen : all)).then(() => info('Copied.'))}><Codicon name="copy" /><span>Copy</span></button>
                  <button className="cd-tool active" disabled={!all.length || !running} title={running ? 'Put the picked cheats (or all) in the running game\'s cheat list' : 'Start the game first'} onClick={addToList}><Codicon name="add" /><span>Add to Cheat List</span></button>
                </>
              ) : (
                <>
                  <button className="cd-tool" disabled={!dirty} onClick={() => setText(savedText)}><Codicon name="discard" /><span>Revert</span></button>
                  <button className="cd-tool active" disabled={!dirty} onClick={() => void save()}><Codicon name="save" /><span>Save</span></button>
                </>
              )}
            </div>
            {mode === 'text' ? (
              <textarea className="input archive-text" spellCheck={false} value={text} onChange={e => setText(e.target.value)}
                onKeyDown={e => { if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 's') { e.preventDefault(); void save(); } }} />
            ) : (
              <div className="archive-cheats">
                {!doc?.folders.length && <p className="muted">No cheats in this file.</p>}
                {doc?.folders.map((f, fi) => {
                  const key = `${fi}`;
                  const open_ = !collapsed.has(key);
                  return (
                    <div key={key} className="archive-section">
                      {(f.name || doc.folders.length > 1) && (
                        <button className="archive-section-head" onClick={() => setCollapsed(c => { const n = new Set(c); if (n.has(key)) { n.delete(key); } else { n.add(key); } return n; })}>
                          <Codicon name={open_ ? 'chevron-down' : 'chevron-right'} /> {f.name || 'Cheats'} <span className="muted">{f.cheats.length}</span>
                        </button>
                      )}
                      {open_ && f.cheats.map((c, ci) => {
                        const k = `${fi}/${ci}`;
                        return (
                          <label key={k} className={`archive-cheat${picked.has(k) ? ' picked' : ''}`}>
                            <input type="checkbox" checked={picked.has(k)} onChange={() => toggle(k)} />
                            <div className="archive-cheat-text">
                              <div className="archive-cheat-name">{c.name}{c.credits.length > 0 && <span className="muted"> · {c.credits.join(', ')}</span>}</div>
                              {c.notes.length > 0 && <div className="muted">{c.notes.join(' ')}</div>}
                              <pre className="archive-codes">{c.codes.join('\n')}</pre>
                            </div>
                          </label>
                        );
                      })}
                    </div>
                  );
                })}
              </div>
            )}
          </div>
        )}
      </div>
    </div>
  );
}

export function renderCheatArchive() {
  return <CheatArchive />;
}
