// What the retail SOCOM II servers listed, as Ps2Emulator's online servers default to (crates/online/src/config.rs):
// the BRIEFING screen's 11 rooms and the 27 default games in each. Shown as the PS2 Online settings' defaults.

/** A BRIEFING-screen room, as the ps2Online.briefingRooms setting holds it. */
export interface BriefingRoom {
  name: string;
  worldId: number;
  maxPlayers: number;
  securityLevel: number;
  /** Byte 0 a rank mask (1 Ensign, 2 Lieutenant, 4 Lt Commander, 8 Captain; 0 open), byte 3 the display order. */
  genericField: number;
  password: string;
}

/** A permanent game listed in every room. */
export interface DefaultGame {
  name: string;
  /** Map IDs in rotation order; the first is its level. */
  maps: number[];
}

const room = (worldId: number, name: string, genericField: number): BriefingRoom =>
  ({ name, worldId, maxPlayers: 256, securityLevel: 0, genericField, password: '' });

export const RETAIL_ROOMS: BriefingRoom[] = [
  room(0x40, 'ENSIGNS ONLY', 0x0010_0001),
  room(0x41, 'LIEUTENANTS ONLY', 0x0200_0002),
  room(0x42, 'LT COMMANDERS ONLY', 0x0300_0004),
  room(0x43, 'CAPTAINS ONLY', 0x0400_0008),
  room(0x44, 'US EAST', 0x0500_0000),
  room(0x45, 'US CENTRAL', 0x0600_0000),
  room(0x46, 'US WEST', 0x0700_0000),
  room(0x47, 'CANADA EAST', 0x0800_0000),
  room(0x48, 'CANADA WEST', 0x0900_0000),
  room(0x49, 'CLAN GAMES', 0x0A00_0000),
  room(0x4A, 'E-SEALs', 0x0B00_0000),
];

export const RETAIL_GAMES: DefaultGame[] = [
  { name: 'Breach Medley', maps: [0x3D, 0x3E, 0x49] },
  { name: 'Demolition Medley', maps: [0x48, 0x53, 0x07, 0x09] },
  { name: 'Escort Medley', maps: [0x34, 0x35, 0x52] },
  { name: 'Extraction Medley', maps: [0x06, 0x0A, 0x0B, 0x47] },
  { name: 'Suppression Medley', maps: [0x02, 0x05, 0x08, 0x33] },
  { name: 'Vigilance', maps: [0x33] },
  { name: 'The Mixer', maps: [0x34] },
  { name: 'Foxhunt', maps: [0x35] },
  { name: 'Sujo', maps: [0x3D] },
  { name: 'Enowapi', maps: [0x3E] },
  { name: 'Shadow Falls', maps: [0x40] },
  { name: 'Fish Hook', maps: [0x47] },
  { name: 'Crossroads', maps: [0x48] },
  { name: 'Sandstorm', maps: [0x49] },
  { name: 'Chain Reaction', maps: [0x51] },
  { name: 'Guidance', maps: [0x52] },
  { name: 'Requiem', maps: [0x53] },
  { name: 'Blizzard', maps: [0x01] },
  { name: 'Frostfire', maps: [0x02] },
  { name: 'Abandoned', maps: [0x05] },
  { name: 'The Ruins', maps: [0x0C] },
  { name: 'Desert Glory', maps: [0x06] },
  { name: 'Night Stalker', maps: [0x07] },
  { name: "Rat's Nest", maps: [0x08] },
  { name: 'Bitter Jungle', maps: [0x09] },
  { name: 'Blood Lake', maps: [0x0A] },
  { name: 'Death Trap', maps: [0x0B] },
];

/** Where the emulated console finds the patch: the emulator's own patch server, behind its network gateway. */
export const EMULATOR_PATCH_URL = 'http://192.0.2.1:80/_socom2-prod/currentpatch/';
