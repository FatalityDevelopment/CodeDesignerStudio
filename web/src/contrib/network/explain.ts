// What each packet is for, in words: the servers a PS2 online game talks to (SCEA's Medius network, run on
// SCE-RT, and Sony's DNAS authentication), the SCERT records that carry everything, the Medius lobby messages and
// the DNAS TLS exchange. The dissector (dissect.ts) attaches these to the layers it decodes.

/** One stop of a PS2 game going online, in the order the game makes them. */
export interface Phase {
  /** The server name the dissector labels traffic with (its port map), or a protocol. */
  id: string;
  name: string;
  about: string;
}

/** How a game goes online: each server it talks to, in order. */
export const PHASES: Phase[] = [
  {
    id: 'DHCP', name: 'Address (DHCP)',
    about: 'The network adapter asks for an IP address, the router (gateway) and the DNS server to use.',
  },
  {
    id: 'DNS', name: 'Name lookup (DNS)',
    about: 'The game looks up the servers it needs by name: the DNAS gateway (gate1.<region>.dnas.playstation.org) and ' +
      'the Medius servers its disc names.',
  },
  {
    id: 'DNAS', name: 'DNAS authentication',
    about: 'Sony\'s Dynamic Network Authentication System: over TLS on port 443 the game proves the console, the disc ' +
      'and the executable are genuine in three request/reply pairs (C1/S1, C2/S2, C3/S3). It ends with a signature the ' +
      'game later posts to the Medius authentication server (DnasSignaturePost). Without it, retail games stop here.',
  },
  {
    id: 'MUIS', name: 'Universe information (MUIS)',
    about: 'The Medius Universe Information Server: the first Medius stop. It lists the game\'s universes (sets of ' +
      'servers, e.g. per region) with the authentication and lobby servers\' addresses, and the news and status.',
  },
  {
    id: 'MAS', name: 'Authentication (MAS)',
    about: 'The Medius Authentication Server: starts the session (SessionBegin), takes the DNAS signature, and logs ' +
      'the account in. It hands back a session key, an access key and the lobby server to go to.',
  },
  {
    id: 'MLS', name: 'Lobby (MLS)',
    about: 'The Medius Lobby Server: everything before and between games. Channels, chat, buddies, clans, stats and ' +
      'ladders, the game list, and creating or joining a game (which names the DME server to use).',
  },
  {
    id: 'NAT', name: 'NAT detection',
    about: 'A UDP service the game uses to learn how its router translates addresses, so players can reach each other.',
  },
  {
    id: 'DME', name: 'Game (DME)',
    about: 'The Distributed Memory Engine server: the game itself. It relays each player\'s game data to the others ' +
      '(object updates for soldiers, grenades and so on, and the game\'s own messages).',
  },
];

const phaseById = new Map(PHASES.map(p => [p.id, p]));

/** What a server (or protocol) the dissector names is for. */
export function phaseAbout(id: string): Phase | undefined {
  return phaseById.get(id);
}

// ── SCERT ────────────────────────────────────────────────────────────────────

/** SCE-RT, the transport every Medius server speaks. */
export const SCERT_ABOUT =
  'SCE-RT (SCERT) is the record layer under every Medius server: [type][length:u16 LE][payload]. With the type\'s top ' +
  'bit set the payload is RC4-encrypted and a 4-byte hash follows the length. App records carry Medius or DME messages; ' +
  'the rest manage the connection (connect, keys, echoes, clock sync).';

const SCERT: Record<string, string> = {
  CLIENT_CONNECT_TCP: 'The client opens its session on this server: the world it wants, its game\'s application id, ' +
    'its RSA public key, and (after authentication) the session and access keys it was given.',
  CLIENT_DISCONNECT: 'The client leaves the server cleanly.',
  CLIENT_APP_BROADCAST: 'Game data from one player for everyone else in the world; the server relays it.',
  CLIENT_APP_SINGLE: 'Game data for one player (the u16 before it is that player\'s index; from the server, the sender\'s).',
  CLIENT_APP_LIST: 'Game data for a list of players (a count and their indexes come first).',
  CLIENT_ECHO: 'A keep-alive: the client checks the connection is still up.',
  SERVER_CONNECT_REJECT: 'The server refused the connection (a bad key, a full world, a banned client...).',
  SERVER_CONNECT_ACCEPT_TCP: 'The server accepted the connection and says which address it sees the client at.',
  SERVER_CONNECT_NOTIFY: 'Another player connected to this world.',
  SERVER_DISCONNECT_NOTIFY: 'A player left this world.',
  SERVER_APP: 'A message from the server itself: a Medius reply or notice on the lobby servers, DME data in a game.',
  CLIENT_APP_TOSERVER: 'A message for the server itself: Medius requests (login, game list, chat...) go in these.',
  UDP_APP: 'Game data sent over the auxiliary UDP channel instead of TCP.',
  CLIENT_SET_RECV_FLAG: 'Which notices the client wants from now on (players connecting and leaving...).',
  CLIENT_SET_AGG_TIME: 'How long the server may hold messages for this client to send them together.',
  CLIENT_FLUSH_ALL: 'Send everything held for aggregation now.',
  CLIENT_FLUSH_SINGLE: 'Send what is held for one player now.',
  SERVER_FORCED_DISCONNECT: 'The server is dropping the client (kicked, timed out, or the server is going down).',
  CLIENT_CRYPTKEY_PUBLIC: 'The client\'s 512-bit RSA public key, so the server can send it an encryption key only it can read.',
  SERVER_CRYPTKEY_PEER: 'The RC4 key for this connection, encrypted with the client\'s RSA key. Records with the encrypted ' +
    'bit set use it from here on.',
  SERVER_CRYPTKEY_GAME: 'The RC4 key every player in this game world shares.',
  CLIENT_CONNECT_TCP_AUX_UDP: 'Connect, asking for an auxiliary UDP channel as well (game servers).',
  CLIENT_CONNECT_AUX_UDP: 'The first packet on the UDP channel, tying it to the TCP connection.',
  CLIENT_CONNECT_READY_AUX_UDP: 'The client\'s UDP channel works.',
  SERVER_INFO_AUX_UDP: 'Where the client should send its UDP traffic.',
  SERVER_CONNECT_ACCEPT_AUX_UDP: 'The server accepted the UDP channel.',
  SERVER_CONNECT_COMPLETE: 'The connection is set up: the client may send app messages now.',
  CLIENT_CRYPTKEY_PEER: 'The client\'s own RC4 key for this connection.',
  SERVER_SYSTEM_MESSAGE: 'A system notice from the server.',
  SERVER_CHEAT_QUERY: 'Anti-cheat: the server asks the client to read or hash a range of its memory and send it back, ' +
    'to catch modified games.',
  SERVER_MEMORY_POKE: 'The server writes into the client\'s memory (used for fixes and anti-cheat).',
  SERVER_ECHO: 'A keep-alive from the server; the client answers it.',
  CLIENT_DISCONNECT_WITH_REASON: 'The client leaves, saying why.',
  CLIENT_CONNECT_READY_TCP: 'The client finished what the server required and is ready.',
  SERVER_CONNECT_REQUIRE: 'Before accepting, the server says what it needs from the client (a key exchange first...).',
  CLIENT_CONNECT_READY_REQUIRE: 'The client has met the server\'s requirements.',
  CLIENT_HELLO: 'The client\'s first record on a connection: the protocol it speaks.',
  SERVER_HELLO: 'The server\'s answer to the client\'s hello.',
  SERVER_STARTUP_INFO_NOTIFY: 'Facts about the server the client needs at the start (its clock, its settings).',
  CLIENT_PEER_QUERY: 'The client asks for another player\'s address, to reach them directly.',
  SERVER_PEER_QUERY_NOTIFY: 'The answer to a peer query: that player\'s address.',
  CLIENT_PEER_QUERY_LIST: 'The client asks for the addresses of several players.',
  SERVER_PEER_QUERY_LIST_NOTIFY: 'The answer: those players\' addresses.',
  CLIENT_WALLCLOCK_QUERY: 'The client asks the server\'s wall-clock time.',
  SERVER_WALLCLOCK_QUERY_NOTIFY: 'The server\'s wall-clock time.',
  CLIENT_TIMEBASE_QUERY: 'The client asks the server\'s time base, to keep game time in step.',
  SERVER_TIMEBASE_QUERY_NOTIFY: 'The server\'s time base.',
  CLIENT_TOKEN_MESSAGE: 'Token traffic: a player claims, releases or asks about a token (a lock on a shared game object).',
  SERVER_TOKEN_MESSAGE: 'The server\'s token news: who holds which token.',
  CLIENT_SYSTEM_MESSAGE: 'A system message from the client.',
  CLIENT_APP_BROADCAST_QOS: 'Game data for everyone, with a delivery guarantee (quality of service).',
  CLIENT_APP_SINGLE_QOS: 'Game data for one player, with a delivery guarantee.',
  CLIENT_APP_LIST_QOS: 'Game data for a list of players, with a delivery guarantee.',
  CLIENT_MAX_MSGLEN: 'The longest record the client accepts.',
  SERVER_MAX_MSGLEN: 'The longest record the server accepts.',
  CLIENT_MULTI_APP_TOSERVER: 'Several app messages for the server in one record.',
  SERVER_MULTI_APP_TOCLIENT: 'Several app messages from the server in one record.',
};

/** What a SCERT record type is for (its name with or without the RT_MSG_ prefix). */
export function scertAbout(name: string): string | undefined {
  return SCERT[name.replace(/^RT_MSG_/, '')];
}

// ── Medius ───────────────────────────────────────────────────────────────────

/** The Medius message classes: the first byte of an app message. */
export const CLASS_ABOUT: Record<string, string> = {
  DME: 'Class 0: on lobby connections, MGCL messages between game servers and the lobby; in a game, DME messages.',
  Lobby: 'Class 1: the Medius lobby protocol (sessions, accounts, games, chat, clans, buddies, stats).',
  Application: 'Class 2: the game\'s own messages.',
  LobbyReport: 'Class 3: reports to the lobby (world and player reports).',
  LobbyExt: 'Class 4: the extended lobby protocol (newer messages: DNAS signature, tickets, generic chat...).',
  LobbyAuth: 'Class 5: authentication messages.',
};

/** What the main Medius messages are for, by name (without a trailing 0/1 variant number). */
const MEDIUS: Record<string, string> = {
  // Session and account
  SessionBegin: 'Starts a Medius session on this server: the first request after connecting. The reply carries the ' +
    'session key every later request quotes.',
  ExtendedSessionBeginRequest: 'Starts a Medius session, with more about the client than SessionBegin.',
  SessionEnd: 'Ends the Medius session.',
  AccountLogin: 'Logs an account in with its name and password (sent to the authentication server).',
  AccountLoginResponse: 'Whether the login worked; on success, the account id, the access key and the lobby world.',
  AnonymousLogin: 'Logs in without an account (a guest).',
  TicketLogin: 'Logs in with a ticket (a token from an earlier authentication) instead of a password.',
  AccountRegistration: 'Creates a new account.',
  AccountLogout: 'Logs the account out.',
  AccountGetProfile: 'Asks for the account\'s profile.',
  AccountUpdateProfile: 'Changes the account\'s profile.',
  AccountUpdatePassword: 'Changes the account\'s password.',
  AccountUpdateStats: 'Saves the account\'s stats (a game-defined block of bytes).',
  AccountUpdateStats_OpenAccess: 'Saves the account\'s stats, through the open-access path.',
  AccountGetID: 'Looks up an account id by name.',
  AccountDelete: 'Deletes the account.',
  DnasSignaturePost: 'Posts the signature DNAS gave the game (console, title or disc id) to the authentication ' +
    'server, proving this client passed DNAS.',
  MachineSignaturePost: 'Posts the console\'s machine signature (used to ban hardware).',
  GetMyIP: 'Asks which public address the server sees the client at.',
  VersionServer: 'Asks the server\'s version.',
  VersionServerResponse: 'The server\'s version text.',
  UtilGetServerVersion: 'Asks the server\'s version.',
  Policy: 'Asks for the usage or privacy policy text, to show before logging in.',
  PolicyResponse: 'The policy text, in pieces (End of Message marks the last).',
  SetLocalizationParams: 'Tells the server the client\'s language and character encoding.',
  GetServerTimeRequest: 'Asks the server\'s time.',
  GetLocations: 'Asks for the locations (regional lobbies) the player can pick.',
  PickLocation: 'Picks a location.',
  // Universes
  GetUniverse: 'Asks the universe information server for this game\'s universes (sets of servers).',
  GetUniverseInformation: 'Asks the universe information server for universes, news or status (by the Info Filter flags).',
  GetUniverse_ExtraInfo: 'Asks for the universes, with extra information.',
  UniverseVariableInformationResponse: 'One universe: its name, the servers\' addresses, its description and status.',
  UniverseNewsResponse: 'A news item for the universe.',
  UniverseStatusListResponse: 'The status of a universe.',
  UniverseVariableSvoURLResponse: 'The universe\'s SVO (web page) address.',
  // Games and channels
  CreateGame: 'Creates a game: its players, level, rules and the game\'s own fields. The lobby picks a DME server for it.',
  CreateGameRequest: 'Creates a game: its players, level, rules and the game\'s own fields.',
  CreateGameResponse: 'Whether the game was made, and its world id.',
  CreateGameOnSelf: 'Creates a game hosted by this console (peer to peer).',
  JoinGame: 'Asks to join a game world.',
  JoinGameRequest: 'Asks to join a game world (by its id, with its password if it has one).',
  JoinGameResponse: 'Whether the player may join; on success, the DME server\'s address and world id to connect to.',
  GameList: 'Asks for a page of the games in the lobby.',
  GameList_ExtraInfo: 'Asks for a page of the games, with their details.',
  GameList_ExtraInfoResponse: 'One game in the list: its name, players, level and settings.',
  GameInfo: 'Asks about one game.',
  GameWorldPlayerList: 'Asks who is in a game.',
  SetGameListFilter: 'Sets a filter on the game list (by level, players, the game\'s fields).',
  ClearGameListFilter: 'Removes game list filters.',
  GetGameListFilter: 'Asks which game list filters are set.',
  GetTotalGames: 'Asks how many games there are.',
  CreateChannel: 'Creates a lobby channel.',
  CreateChannelRequest: 'Creates a lobby channel.',
  JoinChannel: 'Moves the player into a lobby channel (a chat room of the lobby).',
  JoinChannelFwd: 'A channel join passed on to another lobby server.',
  ChannelList: 'Asks for the lobby channels.',
  ChannelList_ExtraInfo: 'Asks for the lobby channels, with their details.',
  ChannelInfo: 'Asks about one channel.',
  GetTotalChannels: 'Asks how many channels there are.',
  LobbyWorldPlayerList: 'Asks who is in the lobby channel.',
  GetLobbyPlayerNames: 'Asks the names of the players in the lobby channel.',
  GetTotalUsers: 'Asks how many players are online.',
  FindWorldByName: 'Looks a game or channel up by name.',
  FindPlayer: 'Looks for a player: where they are online.',
  PlayerInfo: 'Asks about a player.',
  UpdateUserState: 'Tells the lobby what the player is doing now (in the lobby, joining a game, in a game, leaving).',
  WorldReport: 'The host reports its game\'s state to the lobby (players, status, the game\'s fields).',
  PlayerReport: 'A report on a player in a game.',
  EndGameReport: 'The host reports the end of a game and its results.',
  // Chat
  ChatMessage: 'A chat line from the player (to the channel, a clan, or one player).',
  ChatFwdMessage: 'A chat line passed on to the players it is for.',
  GenericChatMessage: 'A chat line from the player (the newer chat protocol).',
  GenericChatFwdMessage: 'A chat line passed on to the players it is for.',
  GenericChatSetFilterRequest: 'Which chat the player wants to see.',
  ChatToggle: 'Turns chat on or off.',
  TextFilter: 'Asks the server to check text against its word filter (names, chat).',
  MediusTextFilter: 'Asks the server to check text against its word filter.',
  BinaryMessage: 'Game-defined bytes for another player, through the lobby.',
  BinaryFwdMessage: 'Game-defined bytes from another player, passed on by the lobby.',
  GetAnnouncements: 'Asks for the server\'s announcements.',
  GetAllAnnouncements: 'Asks for every announcement.',
  // Buddies and clans
  GetBuddyList: 'Asks for the player\'s buddy list.',
  AddToBuddyList: 'Adds a buddy.',
  RemoveFromBuddyList: 'Removes a buddy.',
  GetIgnoreList: 'Asks for the players this player ignores.',
  CreateClan: 'Creates a clan.',
  GetClanByID: 'Asks about a clan by id.',
  GetClanByName: 'Asks about a clan by name.',
  GetMyClans: 'Asks for the player\'s clans.',
  GetClanMemberList: 'Asks for a clan\'s members.',
  // Stats
  LadderList: 'Asks for a page of a stats ladder (the rankings).',
  LadderPosition: 'Asks a player\'s place on a ladder.',
  GetLadderStatsWide: 'Asks a player\'s or clan\'s wide stats.',
  UpdateLadderStatsWide: 'Saves a player\'s or clan\'s wide stats.',
  GetTotalRankings: 'Asks how many are ranked on a ladder.',
  // Errors
  ErrorMessage: 'An error from the server.',
};

/** What a Medius (or MGCL) message is for, by its name. Names not listed get a reading of the name itself. */
export function mediusAbout(name: string): string | undefined {
  const base = name.replace(/[01]$/, '');
  if (MEDIUS[base]) { return MEDIUS[base]; }
  const response = base.match(/^(\w+?)_?Response$/);
  if (response) {
    const request = response[1].replace(/Request$/, '');
    const asked = MEDIUS[request] ?? MEDIUS[`${request}Request`];
    return asked ? `The server's answer to ${request}. (${asked})` : `The server's answer to ${request}.`;
  }
  if (base.startsWith('Server')) { return 'MGCL: a message between a game (DME) server and the lobby, not from a player.'; }
  if (base.startsWith('Util')) { return 'A server-side utility message (between Medius servers).'; }
  if (base.startsWith('File')) { return 'The Medius file service: files stored for the game on the server.'; }
  if (base.startsWith('Billing') || base.startsWith('PurchaseProduct')) { return 'The Medius billing service (subscriptions and purchases).'; }
  if (/Clan/.test(base)) { return 'The clan system: clans, members, invitations, messages and team challenges.'; }
  if (/Buddy|Ignore/.test(base)) { return 'The buddy system: friends and ignored players.'; }
  if (/Ladder|Stats|Rank/.test(base)) { return 'Stats and ladders: the rankings the game keeps on the server.'; }
  if (/Token/.test(base)) { return 'Tokens: locks on shared game objects.'; }
  return undefined;
}

/** What the DME (game server) messages are for. */
export const DME_ABOUT: Record<string, string> = {
  ServerVersion: 'The game server says its version, right after the player connects.',
  Ping: 'Measures the round trip between players; an echo comes back with the same time.',
  ObjectUpdate: 'Changes to one shared game object (a soldier, a grenade...): only the fields that changed, by index.',
  ObjectCreate: 'A new shared game object, with every field of its class.',
  ObjectDestroy: 'A shared game object is gone.',
  EndOfBatch: 'Ends a batch of object messages sent together.',
};

// ── DNAS (TLS) ───────────────────────────────────────────────────────────────

export const TLS_ABOUT =
  'DNAS runs over SSL/TLS on port 443: an HTTP/1.0 exchange inside an encrypted connection. The handshake is visible; ' +
  'the DNAS messages themselves are in the encrypted Application Data records.';

export const TLS_CONTENT: Record<number, { name: string; about: string }> = {
  20: { name: 'Change Cipher Spec', about: 'From here on, this side encrypts with the keys just agreed.' },
  21: { name: 'Alert', about: 'A warning or an error (a closed connection, a certificate the client refused...).' },
  22: { name: 'Handshake', about: 'Setting up the encrypted connection.' },
  23: {
    name: 'Application Data',
    about: 'Encrypted HTTP carrying one DNAS message: from the PS2 a request (C1 identity and proofs, C2 the answer to ' +
      'the server\'s challenge, C3 the final request), from the server its reply (S1 challenge and signed ticket, S2, ' +
      'S3 the result). The game usually opens a new connection for each pair.',
  },
};

export const TLS_HANDSHAKE: Record<number, { name: string; about: string }> = {
  0: { name: 'HelloRequest', about: 'The server asks the client to start a new handshake.' },
  1: { name: 'ClientHello', about: 'The PS2 starts the handshake: the protocol versions and cipher suites it supports, and its random.' },
  2: { name: 'ServerHello', about: 'The DNAS server picks the version and cipher suite (TLS 1.0 / RSA / 3DES on retail DNAS) and sends its random.' },
  11: { name: 'Certificate', about: 'The server\'s certificate chain. The PS2 checks it against the roots built into its DNAS library.' },
  12: { name: 'ServerKeyExchange', about: 'Key exchange parameters from the server.' },
  13: { name: 'CertificateRequest', about: 'The server asks the client for a certificate.' },
  14: { name: 'ServerHelloDone', about: 'The server has sent everything for its half of the handshake.' },
  15: { name: 'CertificateVerify', about: 'The client proves it holds its certificate\'s key.' },
  16: { name: 'ClientKeyExchange', about: 'The PS2 sends the pre-master secret, encrypted with the server certificate\'s RSA key.' },
  20: { name: 'Finished', about: 'A check over the whole handshake, the first encrypted message from this side.' },
};

export const SSL2_HELLO_ABOUT =
  'An SSLv2-format ClientHello: retail PS2 DNAS clients start this way for compatibility, then use TLS 1.0 records.';

/** Known DNAS and Medius host names in DNS lookups. */
export function hostAbout(name: string): string | undefined {
  const n = name.toLowerCase();
  if (/\.dnas\.playstation\.org$/.test(n)) {
    return n.startsWith('gate') ? 'The DNAS gateway: where the game authenticates before going online.' : 'A DNAS server.';
  }
  if (/\.(scea|scee|scei)\.com$|\.online\.scea\.com$/.test(n)) { return 'A Sony online (Medius) server.'; }
  if (/playstation\.(org|com|net)$/.test(n)) { return 'A Sony PlayStation server.'; }
  return undefined;
}

export const DHCP_TYPES: Record<number, { name: string; about: string }> = {
  1: { name: 'Discover', about: 'The PS2 looks for a DHCP server.' },
  2: { name: 'Offer', about: 'A DHCP server offers an address.' },
  3: { name: 'Request', about: 'The PS2 asks for the offered address.' },
  4: { name: 'Decline', about: 'The PS2 refuses the address (it is in use).' },
  5: { name: 'ACK', about: 'The address is the PS2\'s, with the gateway and DNS server to use.' },
  6: { name: 'NAK', about: 'The server refuses the request.' },
  7: { name: 'Release', about: 'The PS2 gives its address back.' },
  8: { name: 'Inform', about: 'The PS2 asks for settings only.' },
};
