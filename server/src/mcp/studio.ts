// The studio MCP server: gives the chat's Claude the workbench to use as the user does. It lists the UI tools and
// passes each call to the Studio server (POST /api/ui/call), which runs it in the Studio tab focused last
// (web/src/contrib/uiControl) and answers what happened. MCP over stdio, newline-delimited JSON-RPC.
//
//   node src/mcp/studio.ts --port 5181
//
// The chat starts it with every session (chat/session.ts); it needs nothing else.

import { resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';

const portArg = process.argv.indexOf('--port');
const port = Number(portArg >= 0 ? process.argv[portArg + 1] : 5181);

type Schema = Record<string, unknown>;
interface Tool { name: string; description: string; inputSchema: Schema }

const str = (description: string, extra: Schema = {}) => ({ type: 'string', description, ...extra });
const num = (description: string) => ({ type: 'number', description });
const bool = (description: string) => ({ type: 'boolean', description });
const obj = (properties: Record<string, Schema>, required: string[] = []): Schema => ({ type: 'object', properties, required, additionalProperties: false });
const REF = num('An element\'s ref from the last ui_snapshot.');

export const TOOLS: Tool[] = [
  {
    name: 'ui_state',
    description: 'What Code Designer Studio shows now: the editor groups and their tabs (which is active, with each editor\'s type and resource), the side bar, panel and secondary side bar, the focused element, any open dialog, quick pick or menu, notifications, and the emulator\'s state. Start here.',
    inputSchema: obj({}),
  },
  {
    name: 'ui_snapshot',
    description: 'The visible UI as an indented tree of what a user sees: roles, names, text, values and states (selected, checked, expanded, disabled). Every element you can act on has a [ref N] for ui_click, ui_type, ui_key, ui_hover, ui_scroll and ui_select. Refs last until the next snapshot. Narrow it with region to keep it short.',
    inputSchema: obj({
      region: str('Part of the window: all (default), editor (the active editor), editors (every group), sidebar, panel, auxiliarybar (the chat side), titlebar, statusbar, activitybar, or overlay (dialogs, quick picks, menus, notifications).', {
        enum: ['all', 'editor', 'editors', 'sidebar', 'panel', 'auxiliarybar', 'titlebar', 'statusbar', 'activitybar', 'overlay'],
      }),
      max_chars: num('Truncate after this many characters (default 20000).'),
    }),
  },
  {
    name: 'ui_click',
    description: 'Clicks an element as the user would (mouse down, up, click), scrolling it into view first. right: true opens its context menu; double: true double-clicks. Answers what changed (the active editor, a menu or dialog that opened).',
    inputSchema: obj({ ref: REF, right: bool('A right click (context menu).'), double: bool('A double click.') }, ['ref']),
  },
  {
    name: 'ui_type',
    description: 'Types text into an input, text area, select-less field or code editor (focusing it first; ref omitted types where the focus is). clear: true replaces what is there; submit: true presses Enter after.',
    inputSchema: obj({ ref: REF, text: str('What to type.'), clear: bool('Select everything first so the text replaces it.'), submit: bool('Press Enter after typing.') }, ['text']),
  },
  {
    name: 'ui_key',
    description: 'Presses a key or shortcut where the focus is (or on ref): "Enter", "Escape", "ArrowDown", "Tab", "F9", "ctrl+g", "ctrl+shift+p". Studio\'s keybindings are VS Code\'s.',
    inputSchema: obj({ keys: str('The key, with modifiers joined by +.'), ref: REF, repeat: num('Times to press it (default 1).') }, ['keys']),
  },
  {
    name: 'ui_hover',
    description: 'Moves the mouse over an element (tooltips, hover cards).',
    inputSchema: obj({ ref: REF }, ['ref']),
  },
  {
    name: 'ui_scroll',
    description: 'Scrolls an element (or the active editor) by dy pixels down (negative: up) and dx right. Virtual lists such as Disassembly and Memory load what scrolls into view.',
    inputSchema: obj({ ref: REF, dx: num('Pixels right.'), dy: num('Pixels down.') }),
  },
  {
    name: 'ui_select',
    description: 'Chooses an option of a drop-down (select) by its value or its text.',
    inputSchema: obj({ ref: REF, value: str('The option\'s value or text.') }, ['ref', 'value']),
  },
  {
    name: 'ui_commands',
    description: 'The workbench\'s commands (as the command palette lists them): id, title, category, keybinding, and whether it can run now. query filters by words.',
    inputSchema: obj({ query: str('Words to look for in titles and ids.') }),
  },
  {
    name: 'ui_run_command',
    description: 'Runs a command by id (from ui_commands), with optional arguments, as the command palette would.',
    inputSchema: obj({ id: str('The command id, e.g. console.showDisassembly.'), args: { type: 'array', description: 'Arguments, for commands that take them.' } }, ['id']),
  },
  {
    name: 'ui_open',
    description: 'Opens something in an editor: a file by path (in the editor its type opens in: a .ps2 card, an HDD image, a workspace, text), or a memory dump to read as a memory space (dump: true), or Disassembly or Memory at an address. Answers the editor opened.',
    inputSchema: obj({
      path: str('A file to open.'),
      dump: bool('Open path as a memory dump: in Disassembly and Memory, as live memory is.'),
      base: str('For a dump: the address its first byte is at (hex, default the space\'s start: 0 for EE RAM).'),
      view: str('disassembly or memory: open that view at address.', { enum: ['disassembly', 'memory'] }),
      address: str('Where to go, in hex: 0x00100000 or 100000.'),
      cpu: str('For disassembly: the CPU (ee, iop); default the first.'),
      space: str('For memory: the memory space id (ee-ram, iop-ram, ee); default the CPU\'s.'),
    }),
  },
  {
    name: 'ui_close',
    description: 'Closes the active editor, or every editor (all: true).',
    inputSchema: obj({ all: bool('Close every editor.') }),
  },
  {
    name: 'device_list',
    description: 'What is connected to the emulator Studio runs: the game, every storage slot (memory cards, the hard disk) with what is in it (path, format, size) and the formats it takes, the expansion slots (the network adapter, the hard disk bay...) with what is fitted, and the controller ports. Start here for anything about memory cards, the hard disk or accessories.',
    inputSchema: obj({}),
  },
  {
    name: 'device_storage',
    description: 'Changes a storage slot as Console Setup does: insert a card or disk (a file, or a folder for a folder memory card), eject it, create a new one (and insert it), or flush (write what the emulator holds to its file now). Slots that swap only while stopped need the game restarted. The user sees Console Setup\'s storage tab.',
    inputSchema: obj({
      action: str('What to do.', { enum: ['insert', 'eject', 'create', 'flush'] }),
      slot: str('The slot id from device_list (e.g. memcard-1, memcard-2, hdd).'),
      path: str('insert / create: the file, or a folder for a folder card.'),
      format: str('create: a format id from device_list (default: the slot\'s first file format; "folder" makes a folder card).'),
      size: num('create: bytes, for media made in several sizes (hard disks); default the first listed.'),
      insert: bool('create: insert it as well (default true).'),
    }, ['action', 'slot']),
  },
  {
    name: 'device_expansion',
    description: 'Fits an option in an expansion slot (device_list lists the slots and their options), e.g. the network adapter with or without its hard disk. Some take effect after a reset.',
    inputSchema: obj({ slot: str('The expansion slot id.'), option: str('The option id.') }, ['slot', 'option']),
  },
  {
    name: 'media_list',
    description: 'Lists what is on a memory card or hard disk image: a card\'s saves (with their titles and sizes) or one save\'s files; a disk\'s partitions, or a partition\'s files and folders (#header holds its attribute-area files: system.cnf, icon.sys...). A card or disk in a running emulator is flushed first, so this shows what the game sees now. The user sees its editor.',
    inputSchema: obj({
      path: str('A memory card (.ps2 image or folder card), a hard disk image, or slot:<id> for what is in an emulator slot (slot:memcard-1).'),
      inner: str('A path inside it, / between parts: a save (BASCUS-97275SOCOMII), or partition/folder (__common/Your Saves). Empty: the top.'),
    }, ['path']),
  },
  {
    name: 'media_extract',
    description: 'Copies something off a memory card or hard disk image: one file, or a whole card save as a .psu. Small text files are answered in place when to is left out.',
    inputSchema: obj({
      path: str('The card or disk, as for media_list.'),
      inner: str('What to copy: save, save/file, or partition/path/file.'),
      to: str('A file to write, or a folder to put it in.'),
    }, ['path', 'inner']),
  },
  {
    name: 'media_import',
    description: 'Puts a save on a memory card (.psu, .max, .cbs, .psv, .xps/.sps, or a folder\'s files). Not while the card is in a running emulator: eject it first with device_storage, then insert it again.',
    inputSchema: obj({
      path: str('The memory card (.ps2 image or folder card).'),
      from: str('The save file to put on it.'),
      overwrite: bool('Replace a save of the same name.'),
    }, ['path', 'from']),
  },
  {
    name: 'media_delete',
    description: 'Deletes a save from a memory card (not while it is in a running emulator: eject it first).',
    inputSchema: obj({ path: str('The memory card.'), save: str('The save\'s folder name, as media_list shows it.') }, ['path', 'save']),
  },
  {
    name: 'ui_wait',
    description: 'Waits for the UI (an emulator call, a scan, a load) before looking again: ms milliseconds, at most 10000.',
    inputSchema: obj({ ms: num('Milliseconds to wait.') }, ['ms']),
  },
];

const INSTRUCTIONS = 'These tools operate Code Designer Studio, the workbench the user is looking at, as the user would: '
  + 'look with ui_state and ui_snapshot, then click, type, press keys, run commands and open editors. The user sees '
  + 'everything you do: your pointer moves to what you act on and a caption says what you are doing. Prefer ui_open '
  + 'and ui_run_command when they reach the goal directly; use refs for the rest. For what is connected to the '
  + 'emulator (memory cards, the hard disk, accessories) use device_list and device_storage; for what is on a card '
  + 'or disk image use media_list, media_extract, media_import and media_delete.';

async function call(tool: string, args: unknown): Promise<{ text: string; isError: boolean }> {
  try {
    const res = await fetch(`http://127.0.0.1:${port}/api/ui/call`, {
      method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ tool, args }),
    });
    const reply = await res.json() as { result?: unknown; error?: string };
    if (!res.ok || reply.error) { return { text: reply.error ?? `The Studio server answered ${res.status}.`, isError: true }; }
    return { text: typeof reply.result === 'string' ? reply.result : JSON.stringify(reply.result, null, 1), isError: false };
  } catch (err) {
    return { text: `The Code Designer Studio server is not reachable on port ${port}: ${(err as Error).message}`, isError: true };
  }
}

/** Answers one JSON-RPC message (undefined for notifications). */
export async function handle(message: { id?: number | string; method?: string; params?: any }): Promise<unknown> {
  const { id, method, params } = message;
  const reply = (result: unknown) => ({ jsonrpc: '2.0', id, result });
  switch (method) {
    case 'initialize':
      return reply({
        protocolVersion: typeof params?.protocolVersion === 'string' ? params.protocolVersion : '2025-06-18',
        capabilities: { tools: {} },
        serverInfo: { name: 'studio', version: '0.1.0' },
        instructions: INSTRUCTIONS,
      });
    case 'ping':
      return reply({});
    case 'tools/list':
      return reply({ tools: TOOLS });
    case 'tools/call': {
      const name = String(params?.name ?? '');
      if (!TOOLS.some(t => t.name === name)) { return { jsonrpc: '2.0', id, error: { code: -32602, message: `No tool ${name}` } }; }
      const { text, isError } = await call(name, params?.arguments ?? {});
      return reply({ content: [{ type: 'text', text }], isError });
    }
    default:
      return id === undefined ? undefined : { jsonrpc: '2.0', id, error: { code: -32601, message: `No method ${method}` } };
  }
}

if (process.argv[1] && import.meta.url.endsWith(process.argv[1].replace(/\\/g, '/').split('/').pop()!)) {
  const lines = createInterface({ input: process.stdin });
  lines.on('line', line => {
    if (!line.trim()) { return; }
    let message: any;
    try { message = JSON.parse(line); } catch { return; }
    void handle(message).then(answer => { if (answer) { process.stdout.write(`${JSON.stringify(answer)}\n`); } });
  });
}
