// The guide Studio writes as labels/README.md beside a console workspace's label sets (once; an edited copy is
// left alone), so an assistant working in the folder knows how to map memory and write scripts.

export const LABELS_README = `# Labels and scripts

This folder holds the label sets Code Designer Studio uses for this console workspace. Labels name addresses,
functions and memory structures; the disassembly, the hints, the call stacks, the Label Manager and CDS
scripts all read them, and Studio reloads a set as soon as its file changes. Edit the files directly.

## Files

- \`<serial>/<set>.json\`: one label set for a game (the serial is the disc's, like \`SCUS-97275\`). Sets are
  Code Designer's label-set format, so Code Designer's own sets can be copied in as they are.
- \`<serial>.formats.json\`: how the disassembly shows data (bytes, halves, words, floats, strings).

## A label set

\`\`\`json
{
  "setName": "player",
  "gameId": "SCUS-97275",
  "isBuiltIn": false,
  "isSystem": false,
  "entries": [
    { "address": "0x0044D648", "name": "PlayerPtr", "type": "Pointer", "comment": "the local player" },
    { "address": "0x0044D648:+0x0014", "parentAddress": "0x0044D648", "offset": "0x0014", "name": "health", "valueType": "float", "type": "Float" },
    { "address": "0x0044D648:+0x0020", "parentAddress": "0x0044D648", "offset": "0x0020", "name": "ammo", "type": "Value", "valueType": "s32" },
    { "address": "0x00123450", "name": "UpdatePlayer", "type": "Function", "argRegs": "a0", "returnRegs": "v0" }
  ]
}
\`\`\`

- \`address\`: hex. A member's address is a path: the parent's address, then \`:+offset\` for each step.
  Each step reads the pointer at the address so far and adds the offset (a null pointer stops it), so a member
  of a pointed-to struct follows the pointer while the game runs.
- \`type\`: Address, Function, Struct, Pointer, Array, ArrayOfPointers, LinkedList, String, Float or Value.
  Arrays take \`elementStride\` and \`elementCount\`; linked lists \`nodeNextOffset\` and \`nodeSize\`.
- \`valueType\`: the value's type: u8, u16, u32, u64, s8, s16, s32, s64, float, double, pointer or string.
- \`comment\`, \`hidden\` (true: not shown in the listing), \`dynamic\`.
- \`space\` (on the set, beside \`setName\`): the memory its addresses are in. Left out for the EE's; \`"iop-ram"\`
  for IOP code and data (IOP RAM addresses, 0 to 0x1FFFFF), shown in the IOP's disassembly. Code Designer's
  module sets named \`IOP: <module>\` are IOP RAM's without it. Live members, values and scripts' \`:refs\`
  use EE sets only.
- Function labels show as \`FNC_<name>\`, with \`argRegs\`/\`returnRegs\` in their signature.

### Mapping a structure

1. Find the pointer (a scan, the Label Manager's references, or code like \`lw a0, ...\`) and label it as a
   Pointer or Struct at its address.
2. Add a member per field: \`address\` = \`<parent>:+<offset>\`, with \`parentAddress\` and \`offset\` set.
3. Check the live values in the Label Manager (Live on) while the game runs; fix offsets until they make sense.

## CDS (Code Designer Script)

Scripts (\`.cds\`) patch the game. Studio checks them as you type and compiles them with the emulator
(\`ps2 cds check|compile <file> --json --labels <this folder>/<serial>\`); Apply sets the codes as a cheat.
The assistant can do the same through the emulator's MCP tools: \`ps2_cds_compile\`, \`ps2_cds_apply\`, \`ps2_asm\`.

\`\`\`cds
include "lib.cds"            // once per compile, relative to this file
const MAX_HP 9999
address $00123450            // where the next instruction goes
hook:
  li v0, MAX_HP              // li/la/setreg, instructions in Code Designer's syntax
  la a0, :PlayerPtr          // :name is a label here or in this game's label sets
  sw v0, $0014(a0)
  jr ra
  nop                        // fill delay slots (warnings say when they are empty)
freeze $0044D660 = $0000270F // cheat-engine codes: freeze [byte|half|word], cond/endcond, timer/endtimer
assert mem[$00123450] == $27BDFFF0   // Apply refuses when memory does not hold this
log "hook installed"
\`\`\`

Also: \`hexcode\`, \`string\`, \`mem[$off] reg += v\`, \`load\`/\`store\`, \`pointer $BASE + $OFF = $VALUE\`,
\`scope name { }\`, \`hi(:x)\`/\`lo(:x)\`, \`blt/bgt/ble/bge[u] rs, rt, :label\`, \`breakpoint\`, \`watchpoint\`,
macros (\`macro m(a, b)\` ... \`endmacro\`), \`if\`/\`else\`/\`endif\`, \`while\`, \`repeat N\`, and \`function f(x) { }\`.
Diagnostics carry Code Designer's codes (CDS0001...).

## Cheat lists

The Cheat Manager keeps a game's cheat lists in \`../cheats/<serial>/<list>.json\` (beside this folder):

\`\`\`json
{
  "title": "My cheats",
  "game": "SCUS-97275",
  "cheats": [
    { "name": "Infinite health", "section": "Player", "enabled": true, "source": "2044D660 0000270F", "notes": "" },
    { "name": "Moon jump", "enabled": false, "source": "freeze half $00347A52 = $03E7" }
  ]
}
\`\`\`

A cheat's \`source\` is raw codes and CDS mixed (one per line). Studio reloads a list when its file changes; Send in
the Cheat Manager applies the ticked cheats every frame through the emulator's cheat engine, or writes them once.
`;
