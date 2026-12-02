// The Online Servers screen: each of the emulator's online servers (ps2debug.v1.Online's Status) with its state and
// traffic, and who is online, refreshed while it is open.

import { useEffect, useState } from 'react';
import { Codicon } from '../../base/Codicon';
import { useSignals } from '../../base/signals';
import { executeCommand } from '../../platform/commands';
import { cdpRemote, status as targetStatus } from '../console/consoleService';
import * as editors from '../../workbench/editorService';

export const ONLINE_SERVERS = 'ps2Online.servers';
const REFRESH_MS = 2000;

/** ps2debug.v1.OnlineServer. */
export interface OnlineServer {
  name: string;
  description: string;
  protocol: string;
  port: number;
  state: string;
  detail: string;
  address: string;
  connections: number;
  total_connections: number;
  requests: number;
  errors: number;
  bytes_in: number;
  bytes_out: number;
  last_activity_ms: number;
}

/** ps2debug.v1.OnlineStatus. */
export interface OnlineStatus {
  running: boolean;
  server_ip: string;
  servers: OnlineServer[];
  activity?: { accounts: number; players_online: number; games: number; players_in_games: number; dnas_logins: number };
}

export function showOnlineServers(): void {
  editors.openEditor({ typeId: ONLINE_SERVERS, resource: 'ps2-online-servers', title: 'Online Servers', icon: 'server-environment' });
}

/** 1.2 KB, 3.4 MB. */
export function formatBytes(bytes: number): string {
  const n = Number(bytes);
  if (n < 1024) { return `${n} B`; }
  const units = ['KB', 'MB', 'GB'];
  let value = n / 1024;
  let unit = 0;
  while (value >= 1024 && unit < units.length - 1) { value /= 1024; unit++; }
  return `${value.toFixed(1)} ${units[unit]}`;
}

/** How long ago `ms` (since the Unix epoch) was: "never", "now", "12 s", "4 min", "2 h". */
export function formatAgo(ms: number, now = Date.now()): string {
  const at = Number(ms);
  if (!at) { return 'never'; }
  const s = Math.max(0, Math.round((now - at) / 1000));
  if (s < 2) { return 'now'; }
  if (s < 60) { return `${s} s ago`; }
  if (s < 3600) { return `${Math.round(s / 60)} min ago`; }
  return `${Math.round(s / 3600)} h ago`;
}

const STATE_LABELS: Record<string, string> = {
  online: 'Online', starting: 'Starting', disabled: 'Off', external: 'External', failed: 'Failed',
};

export function OnlineServers() {
  useSignals();
  const connected = targetStatus().state === 'connected';
  const [status, setStatus] = useState<OnlineStatus | null>(null);
  const [problem, setProblem] = useState('');

  useEffect(() => {
    if (!connected) { setStatus(null); setProblem(''); return; }
    let live = true;
    const refresh = async () => {
      try {
        const next = await cdpRemote<OnlineStatus>('Online', 'Status');
        if (live) { setStatus(next); setProblem(''); }
      } catch (error) {
        if (live) { setStatus(null); setProblem(error instanceof Error ? error.message : String(error)); }
      }
    };
    void refresh();
    const timer = setInterval(() => void refresh(), REFRESH_MS);
    return () => { live = false; clearInterval(timer); };
  }, [connected]);

  const toolbar = (
    <div className="os-toolbar">
      <button className="button secondary" onClick={() => void executeCommand('ps2Online.log')}><Codicon name="output" /> Log</button>
      <button className="button secondary" onClick={() => void executeCommand('workbench.action.openSettings')}><Codicon name="settings-gear" /> Settings</button>
      {status?.running && <span className="os-ip">Consoles are sent to <b>{status.server_ip}</b></span>}
    </div>
  );

  let body;
  if (!connected) {
    body = <div className="os-empty">Start a game in Ps2Emulator with Ps2Emulator: Online turned on, and its online servers show here.</div>;
  } else if (problem) {
    body = <div className="os-empty">This emulator has no online servers to show ({problem}). Ps2Emulator serves them from this version on.</div>;
  } else if (!status) {
    body = <div className="os-empty">Asking the emulator…</div>;
  } else if (!status.running) {
    body = <div className="os-empty">The emulator was started without its online servers. Turn on Ps2Emulator: Online in Settings, then start the game again.</div>;
  } else {
    const a = status.activity;
    body = (
      <>
        {a && (
          <div className="os-activity">
            <Stat label="Players online" value={a.players_online} />
            <Stat label="In games" value={a.players_in_games} />
            <Stat label="Games" value={a.games} />
            <Stat label="Accounts" value={a.accounts} />
            <Stat label="DNAS logins" value={a.dnas_logins} />
          </div>
        )}
        <table className="os-table">
          <thead>
            <tr>
              <th>Server</th><th>Port</th><th>State</th><th className="num">Connected</th><th className="num">Total</th>
              <th className="num">Requests</th><th className="num">Errors</th><th className="num">In</th><th className="num">Out</th>
              <th>Last activity</th>
            </tr>
          </thead>
          <tbody>
            {status.servers.map(s => (
              <tr key={s.name} title={s.address ? `${s.description}, listening on ${s.address}` : s.description}>
                <td><b>{s.name}</b> <span className="os-description">{s.description}</span></td>
                <td className="nowrap">{s.protocol} {s.port}</td>
                <td>
                  <span className={`os-state os-${s.state}`}><span className="os-dot" />{STATE_LABELS[s.state] ?? s.state}</span>
                  {s.detail && <div className="os-detail">{s.detail}</div>}
                </td>
                <td className="num">{s.connections}</td>
                <td className="num">{s.total_connections}</td>
                <td className="num">{s.requests}</td>
                <td className={`num${Number(s.errors) ? ' os-errors' : ''}`}>{s.errors}</td>
                <td className="num">{formatBytes(s.bytes_in)}</td>
                <td className="num">{formatBytes(s.bytes_out)}</td>
                <td className="nowrap">{formatAgo(s.last_activity_ms)}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </>
    );
  }
  return <div className="os">{toolbar}{body}</div>;
}

function Stat({ label, value }: { label: string; value: number }) {
  return <div className="os-stat"><div className="os-stat-value">{value}</div><div className="os-stat-label">{label}</div></div>;
}
