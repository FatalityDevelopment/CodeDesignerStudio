// The file browser behind showFileDialog: places and drives on the left, a path bar with Up, Refresh and New
// Folder, the folder's contents (folders first; sortable by name, date or size), file-type filters, and a file name
// when saving. Double-click or Enter opens a folder or chooses a file; Backspace goes up; typing jumps to a name.

import { useCallback, useEffect, useMemo, useRef, useState, type KeyboardEvent as ReactKeyboardEvent } from 'react';
import { Codicon } from '../base/Codicon';
import { iconFor } from '../base/fileIcons';
import { confirm } from '../platform/dialogs';
import {
  dialogKey, fileDialog, formatSize, matchesFilter, rememberedFolder, rememberFolder, saveTarget, type FileDialogRequest, type FileFilter,
} from '../platform/fileDialog';
import { basename, dirname, environment, fs, joinPath, type FileEntry, type Places } from '../platform/fileSystem';

const ALL_FILES: FileFilter = { label: 'All files', extensions: [] };
const PLACE_ICONS: Record<string, string> = { Home: 'home', Desktop: 'device-desktop', Documents: 'book', Downloads: 'cloud-download', Pictures: 'file-media' };
const DRIVE_ICONS: Record<string, string> = { removable: 'device-mobile', network: 'globe', cd: 'record', fixed: 'server', other: 'server' };

type SortKey = 'name' | 'mtime' | 'size';

interface Listing { path: string; entries: FileEntry[] }

const isRoot = (path: string) => dirname(path) === path;
const looksLikeFile = (path: string) => /\.[^.\\/]+$/.test(path);

function formatDate(ms: number): string {
  if (!ms) { return ''; }
  const d = new Date(ms);
  return `${d.toLocaleDateString()} ${d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })}`;
}

export function FileDialog() {
  const request = fileDialog();
  return request ? <Browser key={`${request.title}|${dialogKey(request)}`} request={request} /> : null;
}

function Browser({ request }: { request: FileDialogRequest }) {
  const mode = request.folders ? 'folder' : request.save ? 'save' : 'open';
  const filters = useMemo(() => [...(request.filters ?? []), ALL_FILES], [request.filters]);
  const [filterIndex, setFilterIndex] = useState(0);
  const [places, setPlaces] = useState<Places | null>(null);
  const [listing, setListing] = useState<Listing | null>(null);
  const [pathText, setPathText] = useState('');
  const [selected, setSelected] = useState<FileEntry | null>(null);
  const [fileName, setFileName] = useState('');
  const [error, setError] = useState<string | null>(null);
  const [loading, setLoading] = useState(false);
  const [sort, setSort] = useState<{ key: SortKey; desc: boolean }>({ key: 'name', desc: false });
  const [newFolder, setNewFolder] = useState<string | null>(null);
  const history = useRef<string[]>([]);
  const current = useRef<string | null>(null);
  const generation = useRef(0);
  const root = useRef<HTMLDivElement>(null);
  const list = useRef<HTMLDivElement>(null);
  const typed = useRef({ text: '', at: 0 });

  const navigate = useCallback(async (path: string, select?: string, remember = true) => {
    const g = ++generation.current;
    setLoading(true);
    try {
      const entries = await fs.list(path);
      if (g !== generation.current) { return; }
      if (remember && current.current && current.current !== path) { history.current.push(current.current); }
      current.current = path;
      setListing({ path, entries });
      setPathText(path);
      setError(null);
      setNewFolder(null);
      setSelected(select ? entries.find(e => e.name.toLowerCase() === select.toLowerCase()) ?? null : null);
      list.current?.scrollTo({ top: 0 });
    } catch (err) {
      if (g === generation.current) { setError(`${path}: ${err instanceof Error ? err.message : String(err)}`); }
    } finally {
      if (g === generation.current) { setLoading(false); }
    }
  }, []);

  // Start at the caller's path, else where this kind of dialog was last used, else home.
  useEffect(() => {
    void fs.places().then(setPlaces).catch(() => setPlaces({ places: [], drives: [] }));
    void (async () => {
      try {
        const home = (await environment()).home;
        const start = request.defaultPath || rememberedFolder(dialogKey(request)) || home;
        const file = mode !== 'folder' && looksLikeFile(start);
        if (file && mode === 'save') { setFileName(basename(start)); }
        const folder = file ? dirname(start) : start;
        // A start folder that is gone falls back to home.
        const exists = await fs.stat(folder).then(() => true, () => false);
        await navigate(exists ? folder : home, exists && file ? basename(start) : undefined, false);
      } catch (err) {
        setError(err instanceof Error ? err.message : String(err));
      }
    })();
    root.current?.focus();
  }, [request, navigate, mode]);

  // Escape closes the dialog even when focus has left it (a prompt it showed has closed), unless a prompt is open.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== 'Escape' || document.querySelector('.dialog-box') || root.current?.contains(e.target as Node)) { return; }
      e.preventDefault();
      request.resolve(undefined);
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [request]);

  // Saving: the name field has focus, with the name before its extension selected (as Windows' Save As).
  const nameField = useRef<HTMLInputElement>(null);
  const nameFocused = useRef(false);
  useEffect(() => {
    const field = nameField.current;
    if (!field || nameFocused.current || !fileName) { return; }
    nameFocused.current = true;
    field.focus();
    const dot = fileName.lastIndexOf('.');
    field.setSelectionRange(0, dot > 0 ? dot : fileName.length);
  }, [fileName]);

  const filter = filters[filterIndex];
  const visible = useMemo(() => {
    const shown = (listing?.entries ?? []).filter(e => e.type === 'directory' || (mode !== 'folder' && matchesFilter(e.name, filter)));
    const dir = sort.desc ? -1 : 1;
    return shown.sort((a, b) => {
      if (a.type !== b.type) { return a.type === 'directory' ? -1 : 1; }
      const by = sort.key === 'name' ? a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: 'base' })
        : sort.key === 'mtime' ? a.mtime - b.mtime : a.size - b.size;
      return by * dir || a.name.localeCompare(b.name);
    });
  }, [listing, filter, mode, sort]);

  const finish = (path: string | undefined) => {
    if (path && listing) { rememberFolder(dialogKey(request), mode === 'folder' ? path : listing.path); }
    request.resolve(path);
  };

  const choose = async (entry: FileEntry | null = selected) => {
    if (!listing) { return; }
    if (mode === 'folder') { finish(entry?.type === 'directory' ? entry.path : listing.path); return; }
    if (mode === 'save') {
      if (!fileName.trim()) { setError('Enter a file name.'); return; }
      const target = saveTarget(listing.path, fileName, request.filters);
      const existing = await fs.stat(target).catch(() => null);
      if (existing?.type === 'directory') { void navigate(target); setFileName(''); return; }
      if (existing && !(await confirm(`${basename(target)} already exists. Do you want to replace it?`, target, 'Replace'))) {
        nameField.current?.focus();
        return;
      }
      finish(target);
      return;
    }
    if (!entry) { setError('Select a file.'); return; }
    if (entry.type === 'directory') { void navigate(entry.path); return; }
    finish(entry.path);
  };

  const activate = (entry: FileEntry) => {
    if (entry.type === 'directory') { void navigate(entry.path); return; }
    if (mode === 'save') { setFileName(entry.name); }
    void choose(entry);
  };

  const select = (entry: FileEntry) => {
    setSelected(entry);
    if (mode === 'save' && entry.type !== 'directory') { setFileName(entry.name); }
    list.current?.querySelector(`[data-path="${CSS.escape(entry.path)}"]`)?.scrollIntoView({ block: 'nearest' });
  };

  const up = () => { if (listing && !isRoot(listing.path)) { void navigate(dirname(listing.path), basename(listing.path)); } };
  const back = () => { const prev = history.current.pop(); if (prev) { void navigate(prev, undefined, false); } };

  const createFolder = async (name: string) => {
    if (!listing || !name.trim()) { setNewFolder(null); return; }
    const path = joinPath(listing.path, name.trim());
    try { await fs.mkdir(path); await navigate(listing.path, name.trim(), false); }
    catch (err) { setError(err instanceof Error ? err.message : String(err)); setNewFolder(null); }
  };

  const onKey = (e: ReactKeyboardEvent) => {
    e.stopPropagation();
    if (e.key === 'Escape') { e.preventDefault(); if (newFolder !== null) { setNewFolder(null); } else { request.resolve(undefined); } return; }
    const tag = (e.target as HTMLElement).tagName;
    if (tag === 'INPUT' || tag === 'SELECT') { return; }
    if (e.key === 'Backspace' || (e.altKey && e.key === 'ArrowUp')) { e.preventDefault(); up(); }
    else if (e.altKey && e.key === 'ArrowLeft') { e.preventDefault(); back(); }
    else if (e.key === 'Enter') { e.preventDefault(); if (selected) { activate(selected); } else { void choose(null); } }
    else if (['ArrowDown', 'ArrowUp', 'Home', 'End', 'PageDown', 'PageUp'].includes(e.key)) {
      e.preventDefault();
      const i = selected ? visible.findIndex(v => v.path === selected.path) : -1;
      const step = ({ ArrowDown: 1, ArrowUp: -1, PageDown: 10, PageUp: -10 } as Record<string, number>)[e.key] ?? 0;
      const target = e.key === 'Home' ? 0 : e.key === 'End' ? visible.length - 1 : i < 0 ? 0 : i + step;
      const next = visible[Math.max(0, Math.min(visible.length - 1, target))];
      if (next) { select(next); }
    } else if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
      // Typing jumps to the first name starting with what was typed (within a second).
      const now = Date.now();
      typed.current = { text: (now - typed.current.at < 1000 ? typed.current.text : '') + e.key.toLowerCase(), at: now };
      const hit = visible.find(v => v.name.toLowerCase().startsWith(typed.current.text));
      if (hit) { select(hit); }
    }
  };

  const submitLabel = request.submitLabel ?? (mode === 'save' ? 'Save' : mode === 'folder' ? 'Select Folder' : 'Open');
  const opensFolder = mode === 'open' && selected?.type === 'directory';
  const canSubmit = !!listing && !loading && (mode === 'folder' || (mode === 'save' ? !!fileName.trim() : !!selected));
  const sortHeader = (key: SortKey, label: string) => (
    <button className={`file-dialog-sort${sort.key === key ? ' active' : ''}`} onClick={() => setSort(s => ({ key, desc: s.key === key ? !s.desc : key !== 'name' }))}>
      {label}{sort.key === key && <Codicon name={sort.desc ? 'arrow-down' : 'arrow-up'} />}
    </button>
  );

  return (
    <div className="dialog-modal-block" onPointerDown={e => { if (e.target === e.currentTarget) { request.resolve(undefined); } }}>
      <div className="file-dialog" role="dialog" aria-modal="true" aria-label={request.title} ref={root} tabIndex={-1} onKeyDown={onKey}>
        <div className="file-dialog-title">
          <span>{request.title}</span>
          <button className="action" title="Close" onClick={() => request.resolve(undefined)}><Codicon name="close" /></button>
        </div>
        <div className="file-dialog-bar">
          <button className="action" title="Back (Alt+Left)" disabled={!history.current.length} onClick={back}><Codicon name="arrow-left" /></button>
          <button className="action" title="Up one folder (Backspace)" disabled={!listing || isRoot(listing.path)} onClick={up}><Codicon name="arrow-up" /></button>
          <button className="action" title="Refresh" disabled={!listing} onClick={() => listing && void navigate(listing.path, selected?.name, false)}><Codicon name="refresh" /></button>
          <input className="input file-dialog-path" value={pathText} spellCheck={false} aria-label="Folder"
            title="Type or paste a folder (or file) path and press Enter"
            onChange={e => setPathText(e.target.value)}
            onKeyDown={e => {
              if (e.key !== 'Enter') { return; }
              e.preventDefault();
              const p = pathText.trim().replace(/^"(.*)"$/, '$1');
              if (looksLikeFile(p) && mode !== 'folder') { void navigate(dirname(p), basename(p)); if (mode === 'save') { setFileName(basename(p)); } }
              else { void navigate(p); }
            }} />
          <button className="action" title="New Folder" disabled={!listing} onClick={() => setNewFolder('New folder')}><Codicon name="new-folder" /></button>
        </div>

        <div className="file-dialog-body">
          <nav className="file-dialog-places" aria-label="Places">
            {!!places?.places.length && <div className="file-dialog-group">Places</div>}
            {places?.places.map(p => (
              <button key={p.path} className={`file-dialog-place${listing?.path === p.path ? ' active' : ''}`} title={p.path} onClick={() => void navigate(p.path)}>
                <Codicon name={PLACE_ICONS[p.name] ?? 'folder'} /> {p.name}
              </button>
            ))}
            {!!places?.drives.length && <div className="file-dialog-group">Drives</div>}
            {places?.drives.map(d => (
              <button key={d.path} className={`file-dialog-place${listing?.path === d.path ? ' active' : ''}`} title={d.path} onClick={() => void navigate(d.path)}>
                <Codicon name={DRIVE_ICONS[d.kind]} /> {d.label ? `${d.label} (${d.path.replace(/\\$/, '')})` : d.path.replace(/\\$/, '')}
              </button>
            ))}
          </nav>

          <div className="file-dialog-list" ref={list} role="listbox" aria-label="Files">
            <div className="file-dialog-head">{sortHeader('name', 'Name')}{sortHeader('mtime', 'Modified')}{sortHeader('size', 'Size')}</div>
            {newFolder !== null && (
              <div className="file-dialog-row selected">
                <span className="file-dialog-name"><Codicon name="folder" />
                  <input className="input file-dialog-rename" autoFocus value={newFolder} spellCheck={false}
                    onFocus={e => e.target.select()} onChange={e => setNewFolder(e.target.value)}
                    onBlur={() => void createFolder(newFolder)}
                    onKeyDown={e => { if (e.key === 'Enter') { e.preventDefault(); void createFolder(newFolder); } }} />
                </span>
              </div>
            )}
            {loading && !listing && <div className="file-dialog-empty">Loading…</div>}
            {listing && !visible.length && newFolder === null && (
              <div className="file-dialog-empty">{mode === 'folder' ? 'No folders here.' : 'Nothing here matches the file type.'}</div>
            )}
            {visible.map(e => (
              <div key={e.path} data-path={e.path} role="option" aria-selected={selected?.path === e.path}
                className={`file-dialog-row${selected?.path === e.path ? ' selected' : ''}`}
                onClick={() => select(e)} onDoubleClick={() => activate(e)}>
                <span className="file-dialog-name" title={e.name}>
                  <Codicon name={e.type === 'directory' ? 'folder' : iconFor(e.name)} className={e.type === 'directory' ? 'file-dialog-folder' : ''} />
                  <span>{e.name}</span>
                </span>
                <span className="file-dialog-meta">{formatDate(e.mtime)}</span>
                <span className="file-dialog-meta num">{e.type === 'directory' ? '' : formatSize(e.size)}</span>
              </div>
            ))}
          </div>
        </div>

        {error && <div className="file-dialog-error"><Codicon name="error" /> {error}</div>}
        <div className="file-dialog-foot">
          {mode === 'save' ? (
            <label className="file-dialog-field">File name
              <input className="input" ref={nameField} value={fileName} spellCheck={false}
                onChange={e => setFileName(e.target.value)} onKeyDown={e => { if (e.key === 'Enter') { e.preventDefault(); void choose(); } }} />
            </label>
          ) : (
            <div className="file-dialog-chosen" title={selected?.path ?? listing?.path}>
              {mode === 'folder' ? (selected?.type === 'directory' ? selected.path : listing?.path) : selected?.path ?? 'No file selected'}
            </div>
          )}
          {mode !== 'folder' && (
            <select className="select file-dialog-filter" value={filterIndex} aria-label="File type" onChange={e => setFilterIndex(Number(e.target.value))}>
              {filters.map((f, i) => <option key={f.label} value={i}>{f.label}{f.extensions.length ? ` (${f.extensions.map(x => `*.${x}`).join(', ')})` : ''}</option>)}
            </select>
          )}
          <button className="button secondary" onClick={() => request.resolve(undefined)}>Cancel</button>
          <button className="button" disabled={!canSubmit} onClick={() => void choose()}>{opensFolder ? 'Open Folder' : submitLabel}</button>
        </div>
      </div>
    </div>
  );
}
