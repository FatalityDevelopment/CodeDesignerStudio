// Discord presence, as Code Designer's: your Discord status shows the console being debugged ("PlayStation 2"), the
// game it runs (or Idle), whether Claude is working in the chat, and the game's box cover. Discord is reached by the
// desktop app (desktop/src/presence.rs, over Discord's local pipe); the workbench only says what to show, through the
// window's `ipc`, which the desktop app's WebView2 has and a browser does not. In a browser this does nothing.

import { effect } from '../../base/signals';
import { getSetting, registerConfiguration } from '../../platform/configuration';
import { consoleInfo } from '../../platform/consoles';
import { coverIndex, coverSerialIn, coverUrl, gameBySerial, normalizeSerial } from '../../platform/gameInfo';
import { chatState } from '../chat/chatService';
import { description, status } from '../console/consoleService';

export const PRESENCE_SETTING = 'discord.presence';
export const APPLICATION_SETTING = 'discord.applicationId';
export const LOGO_SETTING = 'discord.showLogo';
/** Code Designer's Discord application: its name is what Discord shows the presence as. */
export const DEFAULT_APPLICATION_ID = '1490548720293642381';
/** The application's own picture (an art asset uploaded to it): shown when there is no box cover, and small beside
 *  one with discord.showLogo. */
export const LOGO = 'code_designer';

/** What the presence is made from. */
export interface PresenceInput {
  /** The console being debugged ("PlayStation 2"); undefined with no emulator connected. */
  console?: string;
  /** The emulator's own name ("Ps2Emulator"). */
  emulator?: string;
  /** The game it runs. */
  game?: string;
  /** An https URL of the game's box cover. */
  cover?: string;
  /** Whether Claude is working in the chat. */
  ai: boolean;
  /** Whether the application's logo shows small beside the cover too (with no cover it is the picture anyway). */
  logo?: boolean;
  /** Since when (ms) this game, or idling, has been going. */
  since: number;
}

/** Discord's activity (its SET_ACTIVITY shape) for `input`. */
export function presenceActivity(input: PresenceInput): Record<string, unknown> {
  const details = fit(input.game ?? 'Idle');
  const parts = [input.console, input.ai ? 'AI is working' : undefined].filter((p): p is string => !!p);
  const state = parts.length ? fit(parts.join(' · ')) : 'No emulator running';
  // The game's cover is the picture; with no game, or no cover for it, the logo is.
  const studio = input.emulator ? `Code Designer Studio · ${input.emulator}` : 'Code Designer Studio';
  const cover = input.cover && input.game
    ? { large_image: input.cover, large_text: fit(input.emulator ? `${input.game} · ${input.emulator}` : input.game) }
    : undefined;
  const assets = cover
    ? { ...cover, ...(input.logo ? { small_image: LOGO, small_text: fit(studio) } : {}) }
    : { large_image: LOGO, large_text: fit(studio) };
  return { details, state, assets, timestamps: { start: Math.floor(input.since / 1000) } };
}

/** Discord takes 2 to 128 characters in its text fields. */
function fit(text: string): string {
  const t = text.trim();
  if (t.length > 128) { return `${t.slice(0, 127)}…`; }
  return t.length < 2 ? `${t}  `.slice(0, 2) : t;
}

/** The game's box cover as a public https URL Discord can fetch itself (the console pack's cover source). */
export function publicCover(consoleId: string, serial: string | undefined): string | undefined {
  const info = consoleInfo(consoleId);
  if (!info?.covers || !serial?.trim()) { return undefined; }
  const s = normalizeSerial(serial);
  const cover = info.coverIndex ? coverSerialIn(coverIndex(consoleId), s) : s;
  const url = cover ? coverUrl(info.covers, cover) : undefined;
  // Discord takes image URLs of up to 256 characters.
  return url && url.startsWith('https://') && url.length <= 256 ? url : undefined;
}

/** What to tell the desktop app: the application, then the activity (or nothing, to clear it). */
export function presenceMessage(applicationId: string, activity: Record<string, unknown> | null): string {
  return `${applicationId}\n${activity ? JSON.stringify(activity) : ''}`;
}

interface DesktopIpc { postMessage(message: string): void }

export function activatePresence(): void {
  registerConfiguration({
    id: 'discord', title: 'Discord', order: 90, properties: {
      [PRESENCE_SETTING]: {
        type: 'boolean', default: true, common: true,
        description: 'Discord presence (desktop app): your Discord status shows the console you are debugging, the game it runs (or Idle), its box cover, and when Claude is working.',
      },
      [APPLICATION_SETTING]: {
        type: 'string', default: DEFAULT_APPLICATION_ID,
        description: 'The Discord application (client) ID the presence is shown as: its name is what Discord shows.',
      },
      [LOGO_SETTING]: {
        type: 'boolean', default: false,
        description: 'Show the Code Designer logo small beside the game\'s box cover in the Discord presence. With no cover the logo is the picture anyway. It is the application\'s `code_designer` art asset (Discord Developer Portal → Rich Presence → Art Assets).',
      },
    },
  });
  const ipc = (window as unknown as { ipc?: DesktopIpc }).ipc;
  if (!ipc) { return; }
  let since = Date.now();
  let sinceKey = '';
  let last = '';
  effect(() => {
    const d = description();
    const s = status();
    const connected = s.state === 'connected' && !!d && d.system.id !== 'dumps';
    const consoleId = connected ? d.system.id : '';
    const serial = connected ? d.game?.serial || undefined : undefined;
    const game = connected ? d.game?.title?.trim() || gameBySerial(consoleId, serial)?.title || serial : undefined;
    const key = `${consoleId}|${game ?? ''}`;
    if (key !== sinceKey) { sinceKey = key; since = Date.now(); }
    const on = getSetting<boolean>(PRESENCE_SETTING) !== false;
    const id = String(getSetting<string>(APPLICATION_SETTING) ?? '').trim();
    const applicationId = /^\d{5,24}$/.test(id) ? id : DEFAULT_APPLICATION_ID;
    const activity = on ? presenceActivity({
      console: connected ? consoleInfo(consoleId)?.name ?? d.system.name : undefined,
      emulator: connected ? s.hello?.emulator_name || undefined : undefined,
      game,
      cover: connected ? publicCover(consoleId, serial) : undefined,
      ai: !!chatState()?.busy,
      logo: getSetting<boolean>(LOGO_SETTING) === true,
      since,
    }) : null;
    const message = presenceMessage(applicationId, activity);
    if (message === last) { return; }
    last = message;
    ipc.postMessage(message);
  });
}
