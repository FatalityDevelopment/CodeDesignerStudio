// The Label Manager, as Code Designer's: the game's label sets, their labels as a tree (members under the pointers and
// structs they belong to), each with its live value, and a form to add and edit them. Sets are Code Designer's JSON
// files (labelSets.ts); members are found through the game's pointers (liveLabels.ts), so the tree shows a structure
// as it is in the running game.

import { useEffect, useMemo, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { signal } from '../../base/signals';
import { confirm } from '../../platform/dialogs';
import { showFileDialog } from '../../platform/fileDialog';
import { fs } from '../../platform/fileSystem';
import { error as showError, info } from '../../platform/notifications';
import { showInputBox } from '../../platform/quickInput';
import * as editors from '../../workbench/editorService';
import { pauseCount, paused, status } from './consoleService';
import { showDisassembly } from './disassemblyEditor';
import {
  LABEL_TYPES, VALUE_TYPES, childAddress, hexAddress, parsePath, resolvePaths, serializeLabelSet, setSpace, typeOf, EE_SPACE, IOP_SPACE,
  type LabelEntry, type LabelSetData, type LabelType,
} from './labelModel';
import {
  DEFAULT_SET, activeSetName, chooseSet, createSet, deleteEntry, deleteSet, importSet, labelGame, labelSets, putEntry,
  renameSet,
} from './labelSets';
import { readLiveValues, readManyIn } from './liveLabels';

export const LABEL_MANAGER = 'console.labelManager';

/** An address to open the form on (Add to Label Manager), with a serial so asking twice opens it twice. */
const formRequest = signal<{ address: number; serial: number } | null>(null);
let serial = 0;

/** Opens the Label Manager, with the form open on `address` when given (Add to Label Manager). */
export function showLabelManager(address?: number): void {
  editors.openEditor({ typeId: LABEL_MANAGER, resource: 'console-label-manager', title: 'Label Manager', icon: 'tag' });
  if (address !== undefined) { formRequest.set({ address, serial: ++serial }); }
}

/** Code Designer's type badges. */
const BADGE: Record<LabelType, string> = {
  Address: 'Addr', Struct: 'Struct', Function: 'FNC', Array: 'Array', ArrayOfPointers: 'Ptr[]', LinkedList: 'List',
  String: 'Str', Pointer: 'Ptr', Float: 'Float', Value: 'Value',
};
const PAGE_SIZES = [50, 100, 250, 500];
/** Live values are read again this often while Live is on. */
const LIVE_MS = 500;
type SortColumn = 'type' | 'address' | 'name' | 'comment';

interface Row { entry: LabelEntry; depth: number; children: number }

/** The editing form's fields, as text so they can be typed freely. */
interface Form {
  original?: string; parent?: string; offset: string; address: string; name: string; comment: string; type: LabelType;
  valueType: string; dynamic: boolean; hidden: boolean; argRegs: string; returnRegs: string;
  elementStride: string; elementCount: string; nodeNextOffset: string; nodeSize: string;
}

const emptyForm = (address = ''): Form => ({
  offset: '', address, name: '', comment: '', type: 'Address', valueType: '', dynamic: false, hidden: false,
  argRegs: '', returnRegs: '', elementStride: '', elementCount: '', nodeNextOffset: '', nodeSize: '',
});

const formOf = (e: LabelEntry): Form => ({
  original: e.address, parent: e.parentAddress, offset: e.offset !== undefined ? `0x${e.offset.toString(16).toUpperCase()}` : '',
  address: e.parentAddress ? '' : e.address, name: e.name, comment: e.comment ?? '', type: typeOf(e), valueType: e.valueType ?? '',
  dynamic: !!e.dynamic, hidden: !!e.hidden, argRegs: (e.argRegs ?? []).join(', '), returnRegs: (e.returnRegs ?? []).join(', '),
  elementStride: e.elementStride?.toString() ?? '', elementCount: e.elementCount?.toString() ?? '',
  nodeNextOffset: e.nodeNextOffset?.toString() ?? '', nodeSize: e.nodeSize?.toString() ?? '',
});

const number = (text: string): number | undefined => {
  const t = text.trim();
  if (!t) { return undefined; }
  const v = /^0x/i.test(t) || /[a-f]/i.test(t) ? Number.parseInt(t.replace(/^0x/i, ''), 16) : Number.parseInt(t, 10);
  return Number.isNaN(v) ? undefined : v;
};
const list = (text: string) => text.split(',').map(s => s.trim()).filter(Boolean);

/** The entry a form describes, or what is wrong with it. */
export function entryOf(form: Form): LabelEntry | string {
  const name = form.name.trim();
  if (!name) { return 'A label needs a name.'; }
  let address: string;
  let offset: number | undefined;
  if (form.parent) {
    offset = number(form.offset);
    if (offset === undefined || offset < 0) { return 'The offset is a number (hex with 0x, or decimal).'; }
    address = childAddress(form.parent, offset);
  } else {
    const at = number(form.address);
    if (at === undefined || !parsePath(hexAddress(at))) { return 'The address is a hex number, like 0x001C8A00.'; }
    address = hexAddress(at);
  }
  return {
    address, parentAddress: form.parent, offset, name, comment: form.comment.trim() || undefined, type: form.type,
    valueType: form.valueType || undefined, dynamic: form.dynamic, hidden: form.hidden,
    argRegs: form.type === 'Function' ? list(form.argRegs) : undefined,
    returnRegs: form.type === 'Function' ? list(form.returnRegs) : undefined,
    elementStride: form.type === 'Array' ? number(form.elementStride) : undefined,
    elementCount: form.type === 'Array' ? number(form.elementCount) : undefined,
    nodeNextOffset: form.type === 'LinkedList' ? number(form.nodeNextOffset) : undefined,
    nodeSize: form.type === 'LinkedList' ? number(form.nodeSize) : undefined,
  };
}

/** The set's entries as a tree in display order: roots sorted, each followed by its members (when expanded). */
export function treeRows(set: LabelSetData, sort: SortColumn, descending: boolean, expanded: ReadonlySet<string>, keep: (e: LabelEntry) => boolean): Row[] {
  const children = new Map<string, LabelEntry[]>();
  for (const e of set.entries) {
    if (e.parentAddress) { children.set(e.parentAddress, [...children.get(e.parentAddress) ?? [], e]); }
  }
  const key = (e: LabelEntry) => (sort === 'type' ? typeOf(e) : sort === 'name' ? e.name.toLowerCase() : sort === 'comment' ? (e.comment ?? '').toLowerCase() : e.address);
  const roots = set.entries.filter(e => !e.parentAddress && keep(e))
    .sort((a, b) => (key(a) < key(b) ? -1 : key(a) > key(b) ? 1 : 0) * (descending ? -1 : 1));
  const rows: Row[] = [];
  const walk = (e: LabelEntry, depth: number) => {
    const kids = (children.get(e.address) ?? []).sort((a, b) => (a.offset ?? 0) - (b.offset ?? 0));
    rows.push({ entry: e, depth, children: kids.length });
    if (expanded.has(e.address) && depth < 16) { for (const k of kids) { walk(k, depth + 1); } }
  };
  for (const r of roots) { walk(r, 0); }
  return rows;
}

function LabelManager() {
  const sets = labelSets();
  const game = labelGame();
  const active = activeSetName();
  const connected = status().state === 'connected';
  const pauses = pauseCount();
  const isPaused = !!paused();
  const set = sets.find(s => s.setName === active) ?? sets[0];
  const locked = !!set && (set.isSystem || set.isBuiltIn);
  // The space the set's addresses are in (the EE's, or IOP RAM for Code Designer's IOP module sets).
  const space = set ? setSpace(set) : EE_SPACE;
  const [filter, setFilter] = useState('');
  const [typeFilter, setTypeFilter] = useState<'' | LabelType>('');
  const [sort, setSort] = useState<{ column: SortColumn; descending: boolean }>({ column: 'address', descending: false });
  const [page, setPage] = useState(0);
  const [pageSize, setPageSize] = useState(100);
  const [expanded, setExpanded] = useState<Set<string>>(new Set());
  const [live, setLive] = useState(false);
  const [values, setValues] = useState<Map<string, string>>(new Map());
  const [where, setWhere] = useState<Map<string, number | null>>(new Map());
  const [form, setForm] = useState<Form | null>(null);
  const [problem, setProblem] = useState('');
  const request = formRequest();

  // Add to Label Manager: the form, on the address asked for.
  useEffect(() => {
    if (request) { setForm(emptyForm(hexAddress(request.address))); setProblem(''); }
  }, [request?.serial]);

  const f = filter.trim().toLowerCase();
  const keep = (e: LabelEntry) => (!typeFilter || typeOf(e) === typeFilter)
    && (!f || e.address.toLowerCase().includes(f) || e.name.toLowerCase().includes(f) || (e.comment ?? '').toLowerCase().includes(f));
  const rows = useMemo(() => (set ? treeRows(set, sort.column, sort.descending, expanded, keep) : []), [set, sort, expanded, f, typeFilter]);
  const roots = rows.filter(r => r.depth === 0).length;
  const pages = Math.max(1, Math.ceil(roots / pageSize));
  const pageNo = Math.min(page, pages - 1);
  // A page holds `pageSize` roots and the members open under them.
  const shown = useMemo(() => {
    const out: Row[] = [];
    let root = -1;
    for (const r of rows) {
      if (r.depth === 0) { root++; }
      if (root >= pageNo * pageSize && root < (pageNo + 1) * pageSize) { out.push(r); }
    }
    return out;
  }, [rows, pageNo, pageSize]);

  // Live values for the rows shown: once on opening and on each pause, every half second while Live is on.
  const shownKey = shown.map(r => r.entry.address).join('|');
  useEffect(() => {
    if (!connected || !shown.length) { setValues(new Map()); return; }
    let stop = false;
    const read = async () => {
      try {
        const memberPaths = shown.filter(r => r.entry.parentAddress).map(r => r.entry.address);
        const resolved = memberPaths.length ? await resolvePaths(memberPaths, readManyIn(space)) : new Map<string, number | null>();
        const at = (e: LabelEntry) => (e.parentAddress ? resolved.get(e.address) ?? null : parsePath(e.address)?.root ?? null);
        const readable = shown.map(r => ({ entry: r.entry, at: at(r.entry) })).filter((e): e is { entry: LabelEntry; at: number } => e.at !== null && typeOf(e.entry) !== 'Function');
        const got = await readLiveValues(readable, readManyIn(space));
        if (!stop) { setValues(got); setWhere(new Map(shown.map(r => [r.entry.address, at(r.entry)]))); }
      } catch { /* the target went away */ }
    };
    void read();
    const timer = live ? setInterval(read, LIVE_MS) : undefined;
    return () => { stop = true; if (timer) { clearInterval(timer); } };
  }, [connected, shownKey, live, pauses, space]);

  const toggleSort = (column: SortColumn) => setSort(s => ({ column, descending: s.column === column ? !s.descending : false }));
  const sortMark = (column: SortColumn) => (sort.column === column ? (sort.descending ? ' ▼' : ' ▲') : '');
  const goTo = (e: LabelEntry) => {
    const at = e.parentAddress ? where.get(e.address) : parsePath(e.address)?.root;
    if (at === null || at === undefined) { info(`${e.name} has no address now: a pointer on its path is null.`); return; }
    showDisassembly(space === IOP_SPACE ? 'iop' : 'ee', at);
  };

  const save = async () => {
    if (!form || !set) { return; }
    const entry = entryOf(form);
    if (typeof entry === 'string') { setProblem(entry); return; }
    try {
      if (form.original && form.original !== entry.address) { await deleteEntry(set.setName, form.original); }
      await putEntry(set.setName, entry);
      setForm(null);
      setProblem('');
      if (entry.parentAddress) { setExpanded(x => new Set([...x, entry.parentAddress!])); }
    } catch (err) { setProblem((err as Error).message); }
  };

  const remove = async (e: LabelEntry) => {
    if (!set) { return; }
    const members = set.entries.filter(x => x.address.startsWith(`${e.address}:`)).length;
    if (members && !await confirm(`Delete ${e.name} and its ${members} member${members === 1 ? '' : 's'}?`, undefined, 'Delete')) { return; }
    await deleteEntry(set.setName, e.address);
  };

  const newSet = async () => {
    const name = await showInputBox({ title: 'New label set', placeholder: 'Set name (socom2-structs, ai-analysis…)', validate: v => (sets.some(s => s.setName === v.trim()) ? 'There is already a set with that name.' : undefined) });
    if (name?.trim()) { await createSet(name.trim()).catch(err => showError((err as Error).message)); }
  };
  const rename = async () => {
    if (!set || locked) { return; }
    const name = await showInputBox({ title: `Rename ${set.setName}`, value: set.setName });
    if (name?.trim() && name.trim() !== set.setName) { await renameSet(set.setName, name.trim()).catch(err => showError((err as Error).message)); }
  };
  const removeSet = async () => {
    if (!set || locked) { return; }
    if (await confirm(`Delete the label set ${set.setName}?`, `Its ${set.entries.length} labels and its file are deleted.`, 'Delete')) { await deleteSet(set.setName); }
  };
  const importFile = async () => {
    const path = await showFileDialog({ title: 'Import a label set (Code Designer JSON)', key: 'labelSets', filters: [{ label: 'Label sets', extensions: ['json'] }] });
    if (!path) { return; }
    try {
      const name = await importSet(new TextDecoder().decode((await fs.read(path)).bytes), path.replace(/^.*[\\/]/, '').replace(/\.json$/i, ''));
      chooseSet(name);
      info(`Imported the label set ${name}.`);
    } catch (err) { showError(`That file is not a label set: ${(err as Error).message}`); }
  };
  const exportFile = async () => {
    if (!set) { return; }
    const path = await showFileDialog({ title: `Export ${set.setName}`, save: true, key: 'labelSets', defaultPath: `${set.setName}.json`, filters: [{ label: 'Label sets', extensions: ['json'] }] });
    if (path) { await fs.write(path, new TextEncoder().encode(serializeLabelSet(set)), { create: true }); }
  };

  const valueOf = (e: LabelEntry) => {
    if (typeOf(e) === 'Function') { return ''; }
    if (e.parentAddress && where.has(e.address) && where.get(e.address) === null) { return 'null'; }
    return values.get(e.address) ?? (connected ? '…' : '');
  };

  return (
    <div className="lm">
      <div className="cd-toolbar">
        <select className="cd-tool" value={set?.setName ?? ''} onChange={e => chooseSet(e.target.value)} aria-label="Label set" title="The set labels are added to">
          {!sets.length && <option value="">{DEFAULT_SET} (new)</option>}
          {sets.map(s => <option key={s.setName} value={s.setName}>{s.isSystem || s.isBuiltIn ? '🔒 ' : ''}{s.setName} ({s.entries.length}){setSpace(s) === IOP_SPACE ? ' · IOP' : ''}</option>)}
        </select>
        <button className="cd-tool" title="Make a new label set for this game" onClick={() => void newSet()}><Codicon name="new-file" /><span>New Set</span></button>
        <button className="cd-tool" title="Rename this set" disabled={!set || locked} onClick={() => void rename()}><Codicon name="edit" /></button>
        <button className="cd-tool" title="Delete this set" disabled={!set || locked} onClick={() => void removeSet()}><Codicon name="trash" /></button>
        <button className="cd-tool active" title="Add a label" disabled={locked} onClick={() => { setForm(emptyForm()); setProblem(''); }}><Codicon name="add" /><span>Add Label</span></button>
        <span className="spacer" />
        <button className="cd-tool" title="Import a label set (Code Designer JSON)" onClick={() => void importFile()}><Codicon name="cloud-download" /></button>
        <button className="cd-tool" title="Export this set" disabled={!set} onClick={() => void exportFile()}><Codicon name="cloud-upload" /></button>
        <label className={`cd-tool${live ? ' active' : ''}`} title="Read live values every half second (otherwise on opening and on each pause)">
          <input type="checkbox" checked={live} onChange={e => setLive(e.target.checked)} /> Live
        </label>
        <span className={`cd-state ${isPaused ? 'paused' : 'live'}`}>{game || 'no game'}</span>
      </div>
      <div className="cd-panel lm-filters">
        <input className="input" placeholder="Filter by address, name or comment…" value={filter} spellCheck={false} onChange={e => { setFilter(e.target.value); setPage(0); }} />
        <select className="cd-tool" value={typeFilter} onChange={e => { setTypeFilter(e.target.value as LabelType | ''); setPage(0); }}>
          <option value="">All types</option>
          {LABEL_TYPES.map(t => <option key={t} value={t}>{t}</option>)}
        </select>
        <span className="spacer" />
        <button className="cd-tool" disabled={pageNo === 0} onClick={() => setPage(pageNo - 1)} title="Previous page"><Codicon name="chevron-left" /></button>
        <span className="lm-page">Page {pageNo + 1} of {pages} <span className="muted">({roots} labels)</span></span>
        <button className="cd-tool" disabled={pageNo >= pages - 1} onClick={() => setPage(pageNo + 1)} title="Next page"><Codicon name="chevron-right" /></button>
        <select className="cd-tool" value={pageSize} onChange={e => { setPageSize(Number(e.target.value)); setPage(0); }}>
          {PAGE_SIZES.map(n => <option key={n} value={n}>{n} / page</option>)}
        </select>
      </div>
      <div className="lm-table-wrap">
        <table className="cd-table lm-table">
          <thead>
            <tr>
              <th className="lm-col-vis" />
              <th className="lm-col-type"><button className="lm-sort" onClick={() => toggleSort('type')}>Type{sortMark('type')}</button></th>
              <th className="lm-col-addr"><button className="lm-sort" onClick={() => toggleSort('address')}>Address{sortMark('address')}</button></th>
              <th>Live Value</th>
              <th><button className="lm-sort" onClick={() => toggleSort('name')}>Name{sortMark('name')}</button></th>
              <th><button className="lm-sort" onClick={() => toggleSort('comment')}>Comment{sortMark('comment')}</button></th>
              <th className="lm-col-actions" />
            </tr>
          </thead>
          <tbody>
            {shown.map(({ entry: e, depth, children }) => {
              const type = typeOf(e);
              const open = expanded.has(e.address);
              const at = e.parentAddress ? where.get(e.address) : undefined;
              return (
                <tr key={e.address} className={`${e.hidden ? 'disabled' : ''}${form?.original === e.address ? ' selected' : ''}`} onDoubleClick={() => { if (!locked) { setForm(formOf(e)); setProblem(''); } }}>
                  <td className="lm-col-vis">
                    <button className="action" title={e.hidden ? 'Hidden from the listing: show' : 'Shown in the listing: hide'} disabled={locked}
                      onClick={() => set && void putEntry(set.setName, { ...e, hidden: !e.hidden })}><Codicon name={e.hidden ? 'eye-closed' : 'eye'} /></button>
                  </td>
                  <td className="lm-col-type">
                    <span style={{ paddingLeft: depth * 14 }} className="lm-tree">
                      {children ? (
                        <button className="action lm-twisty" onClick={() => setExpanded(x => { const n = new Set(x); if (open) { n.delete(e.address); } else { n.add(e.address); } return n; })}>
                          <Codicon name={open ? 'chevron-down' : 'chevron-right'} />
                        </button>
                      ) : <span className="lm-twisty" />}
                      <span className={`lm-badge lm-badge-${type.toLowerCase()}`}>{BADGE[type]}</span>
                    </span>
                  </td>
                  <td className="lm-col-addr">
                    <button className="link-button cd-table-address" title={e.parentAddress ? `${e.address}\n= 0x${at?.toString(16).toUpperCase().padStart(8, '0') ?? '(null pointer on the way)'} now` : 'Go to it in Disassembly'} onClick={() => goTo(e)}>
                      {e.parentAddress ? `+0x${(e.offset ?? 0).toString(16).toUpperCase()}` : e.address}
                    </button>
                  </td>
                  <td className={`lm-live lm-live-${type.toLowerCase()}`}>{valueOf(e)}</td>
                  <td className="cd-table-name">{e.name}{e.dynamic ? <span className="lm-dynamic" title="Live value polled">●</span> : null}</td>
                  <td className="lm-comment" title={e.comment}>{e.comment}</td>
                  <td className="lm-col-actions">
                    {(type === 'Pointer' || type === 'Struct' || type === 'Array' || type === 'LinkedList') && !locked && (
                      <button className="action" title="Add a member" onClick={() => { setForm({ ...emptyForm(), parent: e.address, offset: '0x0' }); setProblem(''); }}><Codicon name="add" /></button>
                    )}
                    {!locked && <button className="action" title="Edit" onClick={() => { setForm(formOf(e)); setProblem(''); }}><Codicon name="edit" /></button>}
                    {!locked && <button className="action" title="Delete" onClick={() => void remove(e)}><Codicon name="trash" /></button>}
                  </td>
                </tr>
              );
            })}
            {!shown.length && (
              <tr><td colSpan={7} className="muted lm-empty">
                {set ? (f || typeFilter ? 'No labels match.' : 'No labels in this set yet. Add one, or right-click in Disassembly and Add Label.')
                  : 'No label sets for this game yet. Add a label to make one, or import a set from Code Designer.'}
              </td></tr>
            )}
          </tbody>
        </table>
      </div>
      {form && <LabelForm form={form} setForm={setForm} problem={problem} onSave={() => void save()} onCancel={() => { setForm(null); setProblem(''); }} />}
    </div>
  );
}

/** The form for one label: its type, where it is (an address, or its parent and an offset), and the type's fields. */
function LabelForm({ form, setForm, problem, onSave, onCancel }: { form: Form; setForm: (f: Form) => void; problem: string; onSave: () => void; onCancel: () => void }) {
  const field = (key: keyof Form) => (e: { target: { value: string } }) => setForm({ ...form, [key]: e.target.value });
  const keys = (e: { key: string }) => { if (e.key === 'Enter') { onSave(); } else if (e.key === 'Escape') { onCancel(); } };
  return (
    <div className="lm-form">
      <div className="lm-form-title">{form.original ? `Edit ${form.name || 'label'}` : form.parent ? 'Add a member' : 'Add a label'}</div>
      <div className="lm-form-grid">
        <label>Type</label>
        <select className="cd-tool" value={form.type} onChange={field('type')}>{LABEL_TYPES.map(t => <option key={t} value={t}>{t}</option>)}</select>
        {form.parent ? (
          <>
            <label>Parent</label><code className="muted">{form.parent}</code>
            <label>Offset</label><input className="input" value={form.offset} placeholder="0x0010" spellCheck={false} onChange={field('offset')} onKeyDown={keys} />
          </>
        ) : (
          <><label>Address</label><input className="input" value={form.address} placeholder="0x001C8A00" spellCheck={false} autoFocus={!form.original} onChange={field('address')} onKeyDown={keys} /></>
        )}
        <label>Name</label><input className="input" value={form.name} placeholder="PlayerHealth" spellCheck={false} autoFocus={!!form.original || !!form.parent} onChange={field('name')} onKeyDown={keys} />
        <label>Comment</label><input className="input" value={form.comment} placeholder="What it is, and the evidence" onChange={field('comment')} onKeyDown={keys} />
        <label>Value type</label>
        <select className="cd-tool" value={form.valueType} onChange={field('valueType')}>
          <option value="">(by type)</option>
          {VALUE_TYPES.map(t => <option key={t} value={t}>{t}</option>)}
        </select>
        <label>Flags</label>
        <span className="lm-flags">
          <label><input type="checkbox" checked={form.dynamic} onChange={e => setForm({ ...form, dynamic: e.target.checked })} /> Live value</label>
          <label><input type="checkbox" checked={form.hidden} onChange={e => setForm({ ...form, hidden: e.target.checked })} /> Hidden</label>
        </span>
        {form.type === 'Function' && (
          <>
            <label>Arguments</label><input className="input" value={form.argRegs} placeholder="a0=playerPtr, a1=flags" onChange={field('argRegs')} onKeyDown={keys} />
            <label>Returns</label><input className="input" value={form.returnRegs} placeholder="v0=result" onChange={field('returnRegs')} onKeyDown={keys} />
          </>
        )}
        {form.type === 'Array' && (
          <>
            <label>Stride</label><input className="input" value={form.elementStride} placeholder="bytes between elements" onChange={field('elementStride')} onKeyDown={keys} />
            <label>Count</label><input className="input" value={form.elementCount} placeholder="elements (empty: unknown)" onChange={field('elementCount')} onKeyDown={keys} />
          </>
        )}
        {form.type === 'LinkedList' && (
          <>
            <label>Next at</label><input className="input" value={form.nodeNextOffset} placeholder="offset of the next-node pointer" onChange={field('nodeNextOffset')} onKeyDown={keys} />
            <label>Node size</label><input className="input" value={form.nodeSize} placeholder="bytes" onChange={field('nodeSize')} onKeyDown={keys} />
          </>
        )}
      </div>
      {(form.type === 'Pointer' || form.type === 'Struct') && (
        <div className="muted lm-form-note">The address holds a pointer; members are at offsets from where it points. Add them with + on its row.</div>
      )}
      {problem && <div className="lm-form-problem">{problem}</div>}
      <div className="lm-form-actions">
        <button className="cd-tool active" onClick={onSave}>Save</button>
        <button className="cd-tool" onClick={onCancel}>Cancel</button>
      </div>
    </div>
  );
}

export function renderLabelManager() {
  return <LabelManager />;
}
