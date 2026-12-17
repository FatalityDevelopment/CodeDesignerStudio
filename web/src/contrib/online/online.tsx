// PS2 Online: the private online servers Ps2Emulator runs with --online (DNS, DNAS, patch, MUIS, MAS, MLS, NAT, DME).
// Their settings come from the PS2 pack (Settings › Emulators › PlayStation 2 › Online, passed to the emulator as a
// file); here are their log, as the "PS2 Online" output channel, and the Online Servers screen (serverStatus.tsx).

import { registerCommand } from '../../platform/commands';
import { registerEditorType, registerMenuItem } from '../../platform/contributions';
import { getChannel } from '../../platform/output';
import { onOnlineLog, type OnlineLogLine } from '../console/consoleService';
import { ONLINE_SERVERS, OnlineServers, showOnlineServers } from './serverStatus';

export const ONLINE_CHANNEL = 'PS2 Online';

/** A log line as the output channel shows it: `2026-12-02 10:15:03.120 [info] [MAS] text`. */
export function formatLine(line: OnlineLogLine): string {
  const d = new Date(Number(line.time_ms));
  const pad = (n: number, w = 2) => String(n).padStart(w, '0');
  const time = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`;
  return `${time} [${line.level}] [${line.server}] ${line.text}`;
}

export function activateOnline(): void {
  const channel = getChannel(ONLINE_CHANNEL);
  onOnlineLog(line => channel.append(formatLine(line)));

  registerEditorType({ typeId: ONLINE_SERVERS, render: () => <OnlineServers /> });
  registerCommand({ id: 'ps2Online.servers', title: 'Online Servers', category: 'PS2 Online', run: showOnlineServers });
  registerCommand({ id: 'ps2Online.log', title: 'Show Log', category: 'PS2 Online', run: () => channel.show() });
  registerMenuItem({ menu: 'run', group: '6_network', order: 2, command: 'ps2Online.servers' });
}
