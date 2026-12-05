// PS2 Online: the private online servers Ps2Emulator runs with --online (DNS, DNAS, patch, MUIS, MAS, MLS, NAT, DME).
// Their settings (the PS2 Online section, passed to the emulator as a file), their log as the "PS2 Online" output
// channel, and the Online Servers screen (serverStatus.tsx).

import { registerCommand } from '../../platform/commands';
import { registerConfiguration } from '../../platform/configuration';
import { registerEditorType, registerMenuItem } from '../../platform/contributions';
import { getChannel } from '../../platform/output';
import { onOnlineLog, type OnlineLogLine } from '../console/consoleService';
import { EMULATOR_PATCH_URL, RETAIL_GAMES, RETAIL_ROOMS } from './retail';
import { ONLINE_SERVERS, OnlineServers, showOnlineServers } from './serverStatus';
import { packSettingsSection } from '../packs/manifest';

export const ONLINE_CHANNEL = 'PS2 Online';

/** A log line as the output channel shows it: `2026-12-02 10:15:03.120 [info] [MAS] text`. */
export function formatLine(line: OnlineLogLine): string {
  const d = new Date(Number(line.time_ms));
  const pad = (n: number, w = 2) => String(n).padStart(w, '0');
  const time = `${d.getFullYear()}-${pad(d.getMonth() + 1)}-${pad(d.getDate())} ${pad(d.getHours())}:${pad(d.getMinutes())}:${pad(d.getSeconds())}.${pad(d.getMilliseconds(), 3)}`;
  return `${time} [${line.level}] [${line.server}] ${line.text}`;
}

const text = (description: string, order: number, defaultValue = '', path?: 'folder' | 'file') =>
  ({ type: 'string' as const, default: defaultValue, order, description, path });

export function activateOnline(): void {
  registerConfiguration({
    id: 'ps2Online', title: 'PS2 Online', order: 16, parent: packSettingsSection('ps2'), properties: {
      'ps2Online.dnasCertificates': text('The folder with the DNAS gateway\'s TLS certificates: cert-us.pem / cert-eu.pem / cert-jp.pem, each with its -key.pem, and ca-cert.pem (Code Designer\'s multiplayer server keeps them in CodeDesigner.Ps2.Multiplayer\\Certificates). Without them DNAS does not start.', 1, '', 'folder'),
      'ps2Online.dnasPackets': text('The captured DNAS packets each game\'s signed ticket is taken from, laid out as <region>/packets/<lookup>_<operation> (Code Designer\'s CodeDesigner.Ps2.Multiplayer\\Data). A game whose ticket is not cached or captured fails DNAS.', 2, '', 'folder'),
      'ps2Online.dnasRegion': { type: 'string', default: 'us-gw', enum: ['us-gw', 'eu-gw', 'gai-gw'], order: 3, description: 'Which certificate DNAS presents (us-gw: cert-us, eu-gw: cert-eu, gai-gw: cert-jp), and the packet region searched first for a ticket.' },
      'ps2Online.externalDnasServer': text('Send DNAS to another server (an IP address or host name) instead of running it here. Empty: DNAS runs inside the emulator.', 4),
      'ps2Online.dataDirectory': text('Where accounts, clans, stats and DNAS tickets are kept (server-data.json, bans.json, dnas/RSA). Code Designer\'s multiplayer server kept its own next to its program (bin\\Debug\\net8.0\\Data): copy its server-data.json in and its accounts carry over. Empty: %LOCALAPPDATA%\\Ps2Emulator\\online.', 5, '', 'folder'),
      'ps2Online.logLevel': { type: 'string', default: 'info', enum: ['debug', 'info', 'warning', 'error'], order: 6, description: 'How much the PS2 Online output channel shows: debug adds every message\'s bytes.' },
      'ps2Online.universeName': text('The universe\'s name on the game\'s universe screen. Empty: Ps2Emulator.', 10),
      'ps2Online.universeDescription': text('The universe\'s description beside its name.', 11),
      'ps2Online.universeNews': text('News shown at universe select, before logging in.', 12),
      'ps2Online.serverNews': text('The lobby\'s SERVER NEWS panel, after logging in. \\r\\n breaks a line.', 13),
      'ps2Online.announcements': { type: 'array', items: { type: 'string' }, default: [], order: 14, description: 'More news items, each its own entry after the server news.' },
      'ps2Online.eulaText': text('The usage policy players agree to on entering the lobby.', 15),
      'ps2Online.applicationName': text('The game\'s name in find-player and room searches.', 16, 'SOCOM II'),
      'ps2Online.autoCreateAccounts': { type: 'boolean', default: true, order: 20, description: 'Create an account the first time a name logs in. Off: only registered accounts log in.' },
      'ps2Online.allowedAppIds': { type: 'array', items: { type: 'number' }, default: [], order: 21, description: 'The AppIds allowed to connect (SOCOM II NTSC-U reports 10472); empty accepts any. A console refused is logged with its AppId.' },
      'ps2Online.briefingRooms': { type: 'array', default: RETAIL_ROOMS, items: { type: 'object', properties: {
        name: { type: 'string', title: 'Name', default: 'NEW ROOM' },
        worldId: { type: 'number', title: 'World', hex: true, description: 'The room\'s Medius world ID (also its channel ID)' },
        maxPlayers: { type: 'number', title: 'Max players', default: 256 },
        securityLevel: { type: 'number', title: 'Security', description: '0 on every retail room' },
        genericField: { type: 'number', title: 'Rank / order', hex: true, digits: 8, description: 'Byte 0: rank mask (1 Ensign, 2 Lieutenant, 4 Lt Commander, 8 Captain; 0 open to all). Byte 3: display order' },
        password: { type: 'string', title: 'Password', description: 'JoinChannel must present it; empty for none' },
      } }, order: 22, description: 'The BRIEFING screen\'s rooms (the default is the 11 retail rooms). Rank / order: byte 0 is a rank mask (1 Ensign, 2 Lieutenant, 4 Lt Commander, 8 Captain; 0 open to all), byte 3 the display order.' },
      'ps2Online.briefingRoomSortOrder': { type: 'string', default: 'Manual', enum: ['Manual', 'Alphabetical'], order: 23, description: 'The rooms in the order written, or by name.' },
      'ps2Online.defaultGames': { type: 'array', default: RETAIL_GAMES, items: { type: 'object', properties: {
        name: { type: 'string', title: 'Name', default: 'New Game' },
        maps: { type: 'numbers', title: 'Maps', hex: true, description: 'Map IDs in rotation order; the first is the game\'s level' },
      } }, order: 24, description: 'The permanent games listed in every room: [{"name", "maps": [map IDs in rotation order]}]. The default is the 27 retail ones.' },
      'ps2Online.communityRetailReplies': { type: 'boolean', default: false, order: 25, description: 'Answer the community connection\'s VersionServer, SetGameListFilter and PlayerInfo as the retail server did (rooms always get them).' },
      'ps2Online.dmePlayerNotifications': { type: 'boolean', default: false, order: 26, description: 'Tell a game\'s players when others join or leave (SERVER_CONNECT_NOTIFY). Not yet confirmed on hardware.' },
      'ps2Online.universePatchVersion': text('The patch level announced to consoles; one at another level downloads APACHE00.ZDB. Empty: no patch check.', 30, 'r0004'),
      'ps2Online.patchFile': text('The APACHE00.ZDB unpatched consoles download. Empty: <data folder>\\patch\\APACHE00.ZDB.', 31, '', 'file'),
      'ps2Online.universePatchUrl': text('The http:// folder URL consoles download APACHE00.ZDB from (it ends in /). The default is the emulator\'s own patch server behind its network gateway (192.0.2.1); empty means the same.', 32, EMULATOR_PATCH_URL),
      'ps2Online.lobbyPokeStreamFile': text('A captured SERVER_MEMORY_POKE stream (the retail online-code download) replayed to each console that reaches the lobby.', 33, '', 'file'),
      'ps2Online.injections': { type: 'array', default: [], items: { type: 'object', properties: {
        enabled: { type: 'boolean', title: 'On', default: true },
        name: { type: 'string', title: 'Name' },
        file: { type: 'string', title: 'File (.bin)' },
        loadAddress: { type: 'string', title: 'Load address', description: 'EE address, 0x… or decimal' },
        hookAddress: { type: 'string', title: 'Hook address', description: 'Where a J to the entry point is written; empty for none' },
        entryPoint: { type: 'string', title: 'Entry point', description: 'Where the hook jumps; empty: the load address' },
        chunkSize: { type: 'number', title: 'Chunk', default: 512, description: 'Bytes per SERVER_MEMORY_POKE' },
      } }, order: 34, description: 'Binaries pushed into the console at the lobby: [{"name", "file", "loadAddress", "hookAddress", "entryPoint", "chunkSize"}].' },
      'ps2Online.debugApiEnabled': { type: 'boolean', default: true, common: true, order: 40, description: 'Serve the debug API on 127.0.0.1 for the Debug page\'s scripts: lobby clients and their memory, briefing rooms, virtual players, lobby chat and fake game clients, as Code Designer\'s multiplayer server served them (Mods\\SOCOM2\\bots\\socom_bots.py, Mods\\server\\socom_server.py).' },
      'ps2Online.debugApiPort': { type: 'number', default: 10090, minimum: 1, maximum: 65535, order: 41, description: 'The debug API\'s port. The scripts call 10090 (or what this is set to, when Studio\'s settings are on the same machine).' },
    },
  });

  const channel = getChannel(ONLINE_CHANNEL);
  onOnlineLog(line => channel.append(formatLine(line)));

  registerEditorType({ typeId: ONLINE_SERVERS, render: () => <OnlineServers /> });
  registerCommand({ id: 'ps2Online.servers', title: 'Online Servers', category: 'PS2 Online', run: showOnlineServers });
  registerCommand({ id: 'ps2Online.log', title: 'Show Log', category: 'PS2 Online', run: () => channel.show() });
  registerMenuItem({ menu: 'run', group: '6_network', order: 2, command: 'ps2Online.servers' });
}
