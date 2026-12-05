// Types for the Console Debug Protocol messages the workbench uses (proto/consoledbg/v1), as the server sends
// them: field names as in the proto, enums as their names, 64-bit numbers as numbers, bytes as base64.

export interface Address { space: string; address: number }

export interface Value { bytes: string; u64?: number | null }

export interface Bitfield { name: string; lsb: number; width: number; description: string; values: Record<string, string> }

export interface Register {
  id: string;
  name: string;
  aliases: string[];
  bits: number;
  kind: string;
  writable: boolean;
  fields: Bitfield[];
}

export interface RegisterGroup { id: string; name: string; registers: Register[] }

export interface Cpu {
  id: string;
  name: string;
  isa: string;
  alternate_isas: string[];
  big_endian: boolean;
  address_bits: number;
  code_space: string;
  register_groups: RegisterGroup[];
  independently_steppable: boolean;
  capabilities: string[];
}

export interface IoRegister { name: string; address: number; bits: number; access: string; reset_value?: number | null; description: string; fields: Bitfield[] }

export interface Region {
  id: string;
  name: string;
  start: number;
  length: number;
  kind: string;
  description: string;
  mirror_of?: Address | null;
  view: string;
  children: Region[];
  io_registers: IoRegister[];
}

export interface MemorySpace {
  id: string;
  name: string;
  kind: string;
  size: number;
  base: number;
  writable: boolean;
  big_endian: boolean;
  cpus: string[];
  regions: Region[];
  watchable: boolean;
}

export interface Screen {
  id: string;
  name: string;
  width: number;
  height: number;
  aspect_x: number;
  aspect_y: number;
  touch: boolean;
  layout_group: string;
  placement: string;
}

export interface InputControl { id: string; name: string; kind: string; min: number; max: number; pressure: boolean }
export interface InputDevice { id: string; name: string; controls: InputControl[] }
export interface InputPort { id: string; name: string; devices: InputDevice[]; current_device: string; accessory_slots: string[] }

export interface StorageFormat { id: string; name: string; sizes: number[]; extensions: string[] }
export interface StorageMedium { path: string; format: string; size: number; read_only: boolean }
export interface StorageSlot {
  id: string;
  name: string;
  kind: string;
  formats: StorageFormat[];
  hot_swap: boolean;
  current?: StorageMedium | null;
  provided_by: string;
}

export interface ExpansionOption {
  id: string;
  name: string;
  description: string;
  requires_reset: boolean;
  adds_storage: string[];
  adds_spaces: string[];
  adds_settings: string[];
}
export interface ExpansionSlot { id: string; name: string; location: string; options: ExpansionOption[]; current: string }

export interface TargetDescription {
  system: { id: string; name: string; manufacturer: string; variant: string };
  game?: { title: string; serial: string; sha1: string; path: string; region: string } | null;
  cpus: Cpu[];
  spaces: MemorySpace[];
  screens: Screen[];
  input_ports: InputPort[];
  storage: StorageSlot[];
  expansions: ExpansionSlot[];
  cheat_formats: string[];
  capabilities: string[];
  settings_schema_json: string;
  extensions: string[];
  revision: number;
  /** How the emulator draws ("GPU · NVIDIA GeForce GTX 1050 Ti", "CPU"); empty or missing if it does not say. */
  renderer?: string;
}

export interface AddressRange { space: string; address: number; length: number }

/** Code loaded at run time (a PS2 IOP module, an overlay), with where its sections are. */
export interface Module {
  id: string;
  name: string;
  version: string;
  cpu: string;
  sections: Array<{ name: string; range: AddressRange }>;
  sha1: string;
  source: string;
}

/** A thread the OS on a CPU keeps (Threads.List). */
export interface Thread {
  id: string;
  cpu: string;
  name: string;
  state: string;
  pc: number;
  sp: number;
  entry: number;
  priority: number;
  /** What it waits for ("semaphore 4"); empty when it is not waiting. */
  wait: string;
  stack?: AddressRange | null;
}

/** One call on a stack (Threads.CallStack), innermost first. */
export interface StackFrame {
  pc: number;
  sp: number;
  /** Where its function starts, when the emulator found it. */
  function?: number | null;
  function_name: string;
  frame_size: number;
}

/** A Trace record; access traces fill `access`. */
export interface TraceRecord {
  index: number;
  frame: number;
  cpu: string;
  pc: number;
  access?: { address?: Address | null; length: number; write: boolean; value?: Value | null } | null;
  /** The module (a Modules.List id) the code was in when it ran, which may have unloaded since; empty outside one. */
  module?: string;
  /** `pc`'s offset into that module's text. */
  module_offset?: number;
}

export interface Instruction {
  address: number;
  bytes: string;
  mnemonic: string;
  operands: string;
  text: string;
  target?: number | null;
  flow: string;
  in_delay_slot: boolean;
  /** What the instruction does with the values it sees, when hints were asked for (capability code.hints). */
  hint?: string;
  /** Not from CDP: the data format a row the listing shows as data has (".word" rows), see dataFormat.ts. */
  data?: string;
}

export interface Breakpoint {
  id: number;
  kind: string;
  cpu: string;
  address: Address;
  length: number;
  condition: string;
  action: string;
  enabled: boolean;
  temporary: boolean;
  hits: number;
  hit_target: number;
  label: string;
}

/** Base64 to bytes. */
export function fromBase64(text: string): Uint8Array {
  const raw = atob(text);
  const out = new Uint8Array(raw.length);
  for (let i = 0; i < raw.length; i++) { out[i] = raw.charCodeAt(i); }
  return out;
}

/** Bytes to base64. */
export function toBase64(bytes: Uint8Array): string {
  let raw = '';
  for (let i = 0; i < bytes.length; i += 0x8000) { raw += String.fromCharCode(...bytes.subarray(i, i + 0x8000)); }
  return btoa(raw);
}

/** A register value as hex of its width (little-endian bytes, most significant first in the text). */
export function valueHex(value: Value | undefined, bits: number): string {
  if (!value) { return ''; }
  const bytes = fromBase64(value.bytes);
  const digits = Math.ceil(bits / 4);
  let hex = '';
  for (let i = bytes.length - 1; i >= 0; i--) { hex += bytes[i].toString(16).padStart(2, '0'); }
  return hex.padStart(digits, '0').slice(-digits);
}

export function hex(n: number, digits = 8): string {
  return n.toString(16).padStart(digits, '0');
}
