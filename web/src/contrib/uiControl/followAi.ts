// Follow AI, as Code Designer's: while the chat's Claude works in the emulator, Disassembly and Memory go to the
// address it is working at. Code tools (disassemble, breakpoints, run to, references, functions) move Disassembly;
// memory tools (read, write, values, watchpoints) move Memory. Each tool call moves them once, as it starts.

import { effect, untracked } from '../../base/signals';
import { getSetting, registerConfiguration } from '../../platform/configuration';
import { items } from '../chat/chatService';
import { showDisassembly } from '../console/disassemblyEditor';
import { showMemory } from '../console/memoryEditor';
import { description, status } from '../console/consoleService';

export const FOLLOW_SETTING = 'chat.followAi';

const CODE_TOOLS = new Set(['ps2_disassemble', 'ps2_run_to', 'ps2_set_breakpoint', 'ps2_xrefs', 'ps2_functions']);
const MEMORY_TOOLS = new Set(['ps2_read_memory', 'ps2_write_memory', 'ps2_read_values', 'ps2_set_watchpoint']);

/** The emulator MCP's space names as CDP's space ids (ee_ram → ee-ram; ram, iop and spr are short for others). */
export function spaceId(name: string | undefined): string {
  const n = (name ?? 'ee').toLowerCase();
  return ({ ram: 'ee-ram', iop: 'iop-ram', spr: 'scratchpad', ee_virtual: 'ee', rom: 'bios', gs: 'gs-local' } as Record<string, string>)[n] ?? n.replace(/_/g, '-');
}

function address(text: unknown): number | undefined {
  if (typeof text !== 'string') { return undefined; }
  const m = /^\s*(?:0x)?([0-9a-f]{1,8})\s*$/i.exec(text);
  return m ? parseInt(m[1], 16) : undefined;
}

/** Where a tool call works: the view and address to show, or nothing. */
export function followTarget(name: string, input: unknown): { view: 'disassembly' | 'memory'; space: string; address: number } | undefined {
  const tool = name.replace(/^mcp__[^_]+(?:_[^_]+)*?__/, '');
  const args = (input ?? {}) as Record<string, unknown>;
  const first = Array.isArray(args.addresses) ? args.addresses[0] : undefined;
  const at = address(args.address) ?? address(first);
  if (at === undefined) { return undefined; }
  if (CODE_TOOLS.has(tool)) { return { view: 'disassembly', space: 'ee', address: at }; }
  if (MEMORY_TOOLS.has(tool)) { return { view: 'memory', space: spaceId(args.space as string | undefined), address: at }; }
  return undefined;
}

export function activateFollowAi(): void {
  registerConfiguration({
    id: 'chat.ai', title: 'Chat: AI in the Workbench', order: 46, properties: {
      [FOLLOW_SETTING]: {
        type: 'boolean', default: true,
        description: 'Follow AI: while Claude works in the emulator, Disassembly and Memory go to the addresses it reads, writes and disassembles.',
      },
    },
  });
  const seen = new Set<string>();
  effect(() => {
    const list = items();
    untracked(() => {
      if (!getSetting<boolean>(FOLLOW_SETTING) || status().state !== 'connected') { return; }
      for (const item of list) {
        // Only calls running now: a chat opened from history is not work happening now.
        if (item.kind !== 'tool' || item.status !== 'running' || seen.has(item.id)) { continue; }
        // Its input may still be arriving: look again until it has an address.
        const target = followTarget(item.name, item.input);
        if (!target) { continue; }
        seen.add(item.id);
        if (target.view === 'disassembly') {
          const cpu = description()?.cpus.find(c => c.code_space === target.space)?.id ?? description()?.cpus[0]?.id;
          if (cpu) { showDisassembly(cpu, target.address); }
        } else {
          showMemory(target.space, target.address);
        }
      }
    });
  });
}
