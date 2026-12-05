// Game Compatibility, per console: every game the console's pack lists (and any tested or added here), with its box
// cover, and how well our emulators run it, as we test it (our own list, not PCSX2's). Each game has a status, notes,
// and when, with which emulator and which version it was last tested. Each console's list is a JSON file in its pack
// (console.json "compatibility", compatibility.json when it names none), so it ships with the pack and is shared
// through its repository. Games the pack does not list keep their title (and region) in the file:
//
//   { "emulator": "Ps2Emulator", "games": { "SCUS-97275": { "status": "playable", "notes": "…",
//     "tested": "2026-12-01", "emulator": "Ps2Emulator", "version": "0.1.0" },
//     "AMCE": { "status": "ingame", "title": "Mario Kart DS", "region": "USA", … } } }

import { useEffect, useMemo, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { signal } from '../../base/signals';
import { consoleInfo, consoles } from '../../platform/consoles';
import { fs } from '../../platform/fileSystem';
import { gameList, normalizeSerial, type GameEntry } from '../../platform/gameInfo';
import { error as showError, info } from '../../platform/notifications';
import { showInputBox } from '../../platform/quickInput';
import * as editors from '../../workbench/editorService';
import { showCheatArchive } from './cheatArchive';
import { description, status } from './consoleService';
import { GameCover } from './gameCover';
import { VirtualList } from './virtualList';

export const COMPATIBILITY = 'console.compatibility';

export const STATUSES = [
  { id: 'nothing', name: 'Nothing', hint: 'Does not boot, or crashes at once.' },
  { id: 'intro', name: 'Intro', hint: 'Shows logos or the intro, then stops.' },
  { id: 'menus', name: 'Menus', hint: 'Reaches the menus, not the game.' },
  { id: 'ingame', name: 'In-game', hint: 'Plays, with problems that spoil it.' },
  { id: 'playable', name: 'Playable', hint: 'Plays through, with minor problems.' },
  { id: 'perfect', name: 'Perfect', hint: 'No problems found.' },
] as const;
export type Status = typeof STATUSES[number]['id'];

export interface CompatEntry {
  status: Status; notes?: string; tested?: string; version?: string;
  /** The emulator it was tested with, when not the file's. */
  emulator?: string;
  /** For a game the pack's game list does not have: its name and region. */
  title?: string; region?: string;
}
export interface CompatFile { emulator?: string; games: Record<string, CompatEntry> }

const isStatus = (s: unknown): s is Status => STATUSES.some(x => x.id === s);

/** A compatibility file's text as entries (unknown statuses and broken entries dropped). */
export function parseCompat(text: string): CompatFile {
  const data = JSON.parse(text) as { emulator?: unknown; games?: Record<string, Partial<CompatEntry>> };
  const games: Record<string, CompatEntry> = {};
  const str = (v: unknown) => (typeof v === 'string' && v ? v : undefined);
  for (const [serial, e] of Object.entries(data.games ?? {})) {
    if (!e || !isStatus(e.status)) { continue; }
    const fields = { notes: str(e.notes), tested: str(e.tested), emulator: str(e.emulator), version: str(e.version), title: str(e.title), region: str(e.region) };
    games[normalizeSerial(serial)] = {
      status: e.status,
      ...Object.fromEntries(Object.entries(fields).filter(([, v]) => v !== undefined)),
    };
  }
  return { emulator: typeof data.emulator === 'string' ? data.emulator : undefined, games };
}

/** The file as written: games by serial, sorted, two-space JSON. */
export function serializeCompat(file: CompatFile): string {
  const games = Object.fromEntries(Object.keys(file.games).sort().map(k => [k, file.games[k]]));
  return `${JSON.stringify({ ...(file.emulator ? { emulator: file.emulator } : {}), games }, null, 2)}\n`;
}

const chosenConsole = signal<string>('');

/**
 * The games a console's page lists: the pack's game list, then the games its compatibility file has that the list
 * does not (by the title kept with them), then the game running now if neither has it. Undefined while the pack's
 * list loads.
 */
export function compatGames(listed: GameEntry[] | undefined, file: CompatFile | null, running?: GameEntry): GameEntry[] | undefined {
  if (!listed) { return undefined; }
  const keys = new Set(listed.map(g => normalizeSerial(g.serial)));
  const extra: GameEntry[] = [];
  for (const [serial, e] of Object.entries(file?.games ?? {})) {
    if (keys.has(serial)) { continue; }
    keys.add(serial);
    extra.push({ serial, title: e.title ?? serial, ...(e.region ? { region: e.region } : {}) });
  }
  if (running && !keys.has(normalizeSerial(running.serial))) { extra.push(running); }
  return extra.length ? [...listed, ...extra] : listed;
}

export function showCompatibility(consoleId?: string): void {
  if (consoleId) { chosenConsole.set(consoleId); }
  editors.openEditor({ typeId: COMPATIBILITY, resource: 'console-compatibility', title: 'Game Compatibility', icon: 'checklist' });
}

function StatusPill({ value }: { value?: Status }) {
  const s = STATUSES.find(x => x.id === value);
  return <span className={`compat-pill ${value ?? 'untested'}`}>{s?.name ?? 'Untested'}</span>;
}

function Compatibility() {
  const running = status().state === 'connected' ? description() : undefined;
  const all = consoles();
  const consoleId = (chosenConsole() && all.some(c => c.id === chosenConsole()) ? chosenConsole() : undefined)
    ?? (running && all.some(c => c.id === running.system.id) ? running.system.id : (all.find(c => c.gameList) ?? all[0])?.id);
  const info_ = consoleId ? consoleInfo(consoleId) : undefined;
  // A console whose pack lists no games starts empty: its games are the ones tested or added here.
  const listed = consoleId ? (info_?.gameList ? gameList(consoleId) : []) : undefined;
  const [file, setFile] = useState<CompatFile | null>(null);
  const [problem, setProblem] = useState<string | null>(null);
  const [query, setQuery] = useState('');
  const [statusFilter, setStatusFilter] = useState<Status | 'untested' | 'tested' | ''>('');
  const [region, setRegion] = useState('');
  const [selected, setSelected] = useState<string | null>(null);
  const [notes, setNotes] = useState('');

  // Loads this console's list; `current()` turns false once another console is shown, so a slow answer for the one
  // shown before (the page opens on one, then the running console's description arrives) never replaces it.
  const load = async (current: () => boolean) => {
    if (!info_?.compatibility) { setFile({ games: {} }); return; }
    try {
      const res = await fetch(info_.compatibility.url, { cache: 'no-store' });
      const next = res.ok ? parseCompat(await res.text()) : { games: {} };
      if (!current()) { return; }
      setFile(next);
      setProblem(null);
    } catch (err) {
      if (!current()) { return; }
      setProblem(`The compatibility list did not load: ${(err as Error).message}`);
      setFile({ games: {} });
    }
  };
  useEffect(() => {
    let current = true;
    setFile(null);
    void load(() => current);
    return () => { current = false; };
  }, [consoleId]);

  const save = async (next: CompatFile) => {
    setFile(next);
    if (!info_?.compatibility) { showError('This console\'s pack keeps no compatibility list.'); return; }
    try {
      await fs.write(info_.compatibility.path, new TextEncoder().encode(serializeCompat(next)), { create: true });
    } catch (err) { showError(`Saving the compatibility list: ${(err as Error).message}`); }
  };

  const runningGame: GameEntry | undefined = running?.system.id === consoleId && running?.game && (running.game.serial || running.game.title)
    ? { serial: running.game.serial || running.game.title, title: running.game.title || running.game.serial, ...(running.game.region ? { region: running.game.region } : {}) }
    : undefined;
  const runningSerial = runningGame ? normalizeSerial(runningGame.serial) : undefined;
  const games = useMemo(() => compatGames(listed, file, runningGame), [listed, file, runningGame?.serial, runningGame?.title]);
  const listedKeys = useMemo(() => new Set((listed ?? []).map(g => normalizeSerial(g.serial))), [listed]);
  const regions = useMemo(() => [...new Set((games ?? []).map(g => g.region).filter((r): r is string => !!r))].sort(), [games]);
  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    const list = (games ?? []).filter(g => {
      const entry = file?.games[normalizeSerial(g.serial)];
      if (statusFilter === 'untested' && entry) { return false; }
      if (statusFilter === 'tested' && !entry) { return false; }
      if (statusFilter && statusFilter !== 'untested' && statusFilter !== 'tested' && entry?.status !== statusFilter) { return false; }
      if (region && g.region !== region) { return false; }
      return !q || g.title.toLowerCase().includes(q) || g.serial.toLowerCase().includes(q) || normalizeSerial(g.serial).toLowerCase().includes(q);
    });
    // The running game first, then tested games, then the rest by title.
    const rank = (g: GameEntry) => (normalizeSerial(g.serial) === runningSerial ? 0 : file?.games[normalizeSerial(g.serial)] ? 1 : 2);
    return list.sort((a, b) => rank(a) - rank(b) || a.title.localeCompare(b.title));
  }, [games, file, query, statusFilter, region, runningSerial]);

  const current = shown.find(g => normalizeSerial(g.serial) === selected) ?? (selected ? games?.find(g => normalizeSerial(g.serial) === selected) : undefined) ?? shown[0];
  const currentKey = current ? normalizeSerial(current.serial) : '';
  const entry = file?.games[currentKey];
  useEffect(() => { setNotes(entry?.notes ?? ''); }, [currentKey, entry?.notes]);

  const counts = useMemo(() => {
    const c: Record<string, number> = {};
    for (const e of Object.values(file?.games ?? {})) { c[e.status] = (c[e.status] ?? 0) + 1; }
    return c;
  }, [file]);

  const setEntry = (serial: string, change: Partial<CompatEntry> | null, game?: GameEntry) => {
    if (!file) { return; }
    const games_ = { ...file.games };
    if (change === null) { delete games_[serial]; }
    else {
      // A game the pack does not list keeps its name here, or the page would only know its serial.
      const named = !listedKeys.has(serial) && game ? { title: game.title, ...(game.region ? { region: game.region } : {}) } : {};
      const base = games_[serial] ?? { status: 'nothing' as Status };
      games_[serial] = { ...base, ...named, ...change };
      if (!games_[serial].notes) { delete games_[serial].notes; }
    }
    const emulator = file.emulator ?? (running?.system.id === consoleId ? status().hello?.emulator_name : undefined);
    // An entry names its emulator only when it is not the file's.
    if (change !== null && games_[serial].emulator === emulator) { delete games_[serial].emulator; }
    void save({ ...file, emulator, games: games_ });
  };
  // Today, and the emulator running this console now (its name too, when the file is another's).
  const testedNow = (): Partial<CompatEntry> => {
    const hello = status().state === 'connected' && running?.system.id === consoleId ? status().hello : undefined;
    return {
      tested: new Date().toISOString().slice(0, 10),
      ...(hello?.emulator_version ? { version: hello.emulator_version } : {}),
      ...(hello?.emulator_name && hello.emulator_name !== file?.emulator ? { emulator: hello.emulator_name } : {}),
    };
  };
  const addGame = async () => {
    if (!file || !consoleId) { return; }
    const title = (await showInputBox({ title: `Add a ${info_?.name ?? 'console'} game: its title`, placeholder: 'Mario Kart DS' }))?.trim();
    if (!title) { return; }
    const code = (await showInputBox({ title: `${title}: its serial or game code (optional; empty uses the title)`, placeholder: 'SLUS-21693, AMCE…' }))?.trim();
    const key = normalizeSerial(code || title);
    if (file.games[key] || listedKeys.has(key)) { setSelected(key); info(`${title} is already listed.`); return; }
    setEntry(key, { status: 'nothing', ...testedNow() }, { serial: key, title });
    setSelected(key);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') { return; }
    const i = shown.findIndex(g => normalizeSerial(g.serial) === currentKey);
    const next = shown[Math.max(0, Math.min(shown.length - 1, i + (e.key === 'ArrowDown' ? 1 : -1)))];
    if (next) { setSelected(normalizeSerial(next.serial)); e.preventDefault(); }
  };

  if (!all.length) {
    return <div className="editor-message">No console pack is installed. Install or enable one in the Consoles view.</div>;
  }
  const total = games?.length ?? 0;
  const tested = Object.keys(file?.games ?? {}).length;
  return (
    <div className="compat" onKeyDown={onKeyDown}>
      <div className="compat-header">
        <h1>Game Compatibility</h1>
        {all.length > 1 && (
          <select className="select" value={consoleId} aria-label="Console" onChange={e => { chosenConsole.set(e.target.value); setSelected(null); setQuery(''); setRegion(''); setStatusFilter(''); }}>
            {all.map(c => <option key={c.id} value={c.id}>{c.name}</option>)}
          </select>
        )}
        <button className="button secondary" disabled={!file} title="Add a game this console's pack does not list" onClick={() => void addGame()}><Codicon name="add" /> Add Game…</button>
        <span className="muted">{games ? `${tested} of ${total.toLocaleString()} games tested${file?.emulator ? ` with ${file.emulator}` : ''}` : 'Loading the game list…'}</span>
      </div>
      <div className="compat-stats" role="tablist">
        <button className={`compat-stat${statusFilter === '' ? ' active' : ''}`} onClick={() => setStatusFilter('')}>All <b>{total.toLocaleString()}</b></button>
        <button className={`compat-stat${statusFilter === 'tested' ? ' active' : ''}`} onClick={() => setStatusFilter('tested')}>Tested <b>{tested}</b></button>
        {STATUSES.map(s => (
          <button key={s.id} className={`compat-stat ${s.id}${statusFilter === s.id ? ' active' : ''}`} title={s.hint} onClick={() => setStatusFilter(statusFilter === s.id ? '' : s.id)}>
            <span className={`compat-dot ${s.id}`} />{s.name} <b>{counts[s.id] ?? 0}</b>
          </button>
        ))}
        <button className={`compat-stat${statusFilter === 'untested' ? ' active' : ''}`} onClick={() => setStatusFilter(statusFilter === 'untested' ? '' : 'untested')}>Untested <b>{(total - tested).toLocaleString()}</b></button>
      </div>
      {problem && <div className="chat-notice"><Codicon name="warning" /> <span>{problem}</span></div>}
      <div className="compat-body">
        <div className="compat-list-pane">
          <div className="compat-filters">
            <input className="input" placeholder="Search titles and serials" value={query} onChange={e => setQuery(e.target.value)} />
            <select className="select" value={region} onChange={e => setRegion(e.target.value)} aria-label="Region">
              <option value="">All regions</option>
              {regions.map(r => <option key={r} value={r}>{r}</option>)}
            </select>
          </div>
          {!games ? <div className="editor-loading" /> : (
            <VirtualList className="compat-list" rowHeight={52} items={shown} selectedIndex={shown.findIndex(g => normalizeSerial(g.serial) === currentKey)} render={g => {
              const key = normalizeSerial(g.serial);
              const e = file?.games[key];
              return (
                <div className={`compat-row${key === currentKey ? ' selected' : ''}`} role="option" aria-selected={key === currentKey} onClick={() => setSelected(key)}>
                  <GameCover console={consoleId!} serial={g.serial} title={g.title} className="tiny" />
                  <div className="compat-row-text">
                    <div className="compat-row-title">{g.title}</div>
                    <div className="muted compat-row-sub">{g.serial}{g.region ? ` · ${g.region}` : ''}{key === runningSerial ? ' · running now' : ''}</div>
                  </div>
                  <StatusPill value={e?.status} />
                </div>
              );
            }} />
          )}
          {games && !shown.length && <p className="muted compat-none">{games.length ? 'No games match.' : `No ${info_?.name ?? ''} games yet: its pack lists none. Start one, or Add Game…`}</p>}
        </div>
        {current && (
          <div className="compat-detail">
            <GameCover console={consoleId!} serial={current.serial} title={current.title} className="large" />
            <div className="compat-detail-text">
              <h2>{current.title}</h2>
              <div className="cd-badges">
                <span className="cd-badge">{current.serial}</span>
                {current.region && <span className="cd-badge">{current.region}</span>}
                {currentKey === runningSerial && <span className="cd-badge live">Running now</span>}
              </div>
              <div className="compat-title">Status</div>
              <div className="compat-choices" role="radiogroup">
                {STATUSES.map(s => (
                  <button key={s.id} role="radio" aria-checked={entry?.status === s.id} title={s.hint}
                    className={`compat-choice ${s.id}${entry?.status === s.id ? ' active' : ''}`}
                    onClick={() => setEntry(currentKey, { status: s.id, ...testedNow() }, current)}>
                    <span className={`compat-dot ${s.id}`} />{s.name}
                  </button>
                ))}
              </div>
              <div className="muted compat-hint">{STATUSES.find(s => s.id === entry?.status)?.hint ?? 'Not tested yet. Pick how far it gets.'}</div>
              <div className="compat-title">Notes</div>
              <textarea className="input compat-notes" placeholder="What works, what does not, settings it needs…" value={notes} disabled={!entry}
                onChange={e => setNotes(e.target.value)} onBlur={() => { if (entry && notes !== (entry.notes ?? '')) { setEntry(currentKey, { notes: notes.trim() }); } }} />
              {entry && (
                <div className="muted compat-tested">
                  {entry.tested ? `Tested ${entry.tested}` : 'Tested'}{entry.emulator || entry.version ? ` with ${entry.emulator ?? file?.emulator ?? 'the emulator'}${entry.version ? ` ${entry.version}` : ''}` : ''}
                </div>
              )}
              <div className="account-buttons">
                {entry && <button className="button secondary" title="Today, with the running emulator's version" onClick={() => { setEntry(currentKey, testedNow()); info(`Marked ${current.title} as tested today.`); }}><Codicon name="history" /> Tested Again</button>}
                <button className="button secondary" onClick={() => showCheatArchive(current.serial)}><Codicon name="symbol-event" /> Cheats in the Archive</button>
                {entry && <button className="button secondary" onClick={() => setEntry(currentKey, null)}><Codicon name="discard" /> Clear</button>}
              </div>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}

export function renderCompatibility() {
  return <Compatibility />;
}
