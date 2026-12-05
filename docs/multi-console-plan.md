# Multi-console Code Designer: one debugger, many emulators

## Context

Code Designer was built for the PS2, which was the testing ground. The real target is the **PX86** family that you and your partner build. PX86 (FatalityDevelopment/PX86, private, checked out at `F:\Projects\PX86-ps2`) has emulators for almost every console, and each should be debuggable and AI-drivable the way PS2 is today: debugger, cheat engine tools, scripting, controllers, memory cards, HDD, accessories, config screens, a game view, and deep memory mapping. Later this extends to PC, with the same look and feel everywhere.

The constraint is the user's machine: Studio must not need every emulator, and must not show or load support for consoles that aren't installed.

Today the pattern is a fork per console. `CodeDesignerNDS` is a renamed copy of Code Designer (`CodeDesigner.Ps2.*` → `CodeDesigner.Nds.*`), with its own PINE client, bridge and 48 MCP tools. This plan replaces forks with **one Studio + one protocol + a small pack per console.**

### What exists

**PX86** is C#/.NET 10: one `PX86.exe` that loads each console as a DLL through `IConsoleRegistration` (`PX86/Program.cs` `RegisterSupportedConsoles`).
- **Shared interfaces** in `PX86/System/GameConsole.cs`:
  - `IConsoleBackend`: load game, start, restart, save-state slots, live settings, tear down.
  - `IConsoleDebugger`: `MemoryRegions`, `Processors`, `Read/WriteMemory`, `ReadRegisters`, `WriteRegister`, `Breakpoints`, `Disassemble`, `Paused`.
- **Shared assemblers and disassemblers** for every CPU, in `PX86/Assembly/<CPU>/`: 6502, 65816, SPC700, SM83, ARM7/ARM9, R3000A+GTE, R5900, VU, VR4300, RSP, Gekko, and the SNES coprocessors.
- **Shared plumbing:** video (`GraphicsSystem`, Vulkan), audio (`AudioSystem`), settings pages (`ConsoleSettingsPage` with Toggle/Dropdown/Slider/key bindings), the save-state slot UI, and PINE (port 28011, with host extensions to list and switch consoles).
- **Real cores:** PS2 (283k lines), N64, SNES, GBA, NES, GB and GBC.
- **Stubs:** NDS, PS1 and GBA SP (the real DS emulator is the separate `PX86-NintendoDS`). GameCube is empty.
- **Gaps:**
  - Breakpoints are stored but not wired into the CPUs in most cores.
  - There is no frame stream (the GS-stream opcodes are "not implemented"), no cheat engine (the menu is a placeholder) and no gRPC.
  - Devices exist only in places: N64 has an Expansion Pak and a Controller Pak on port 1; PS2 has memory cards, multitap, the DEV9 HDD and network, and USB.

**Ps2Emulator (Rust)** has a rich gRPC debug server (`proto/ps2debug.proto`), but it's PS2-shaped: a fixed `AddressSpace` enum and EE/IOP register messages. It also has an MCP server.

**Studio** has typed registries in `web/src/platform/` returning `Disposable`s. All features are compiled in, with no extension loader yet.

**Code Designer's PS2 knowledge** comes from regex scripts over four PCSX2 files: 334 hardware labels, 256 syscalls, and 859 IOP exports in 51 modules. Runtime IOP module labelling was deleted in `ca816e5`, and there's no ELF symbol use, signature matching or system structs.

### Decisions so far
- **Emulators:** ours (PX86, Ps2Emulator) speak the protocol natively; third-party emulators join through adapters.
- **Install:** emulators install on demand, or you point Studio at one you have.
- **Scripting:** one TypeScript API; CDS-style languages per console.
- **Labels:** shared as files in git.
- **SDK signatures:** built locally by each user from SDKs they have.
- **PS2:** both PS2 emulators (Ps2Emulator and PX86's PS2 core) serve CDP, and the user picks one. Ps2Emulator's existing debugger is the reference that PX86's PS2 core is checked against.
- **DS:** PX86-NintendoDS stays a separate emulator with its own CDP server.
- **Who changes PX86:** your partner implements the PX86 side. Our side delivers:
  - the protocol (proto, generated C# client and server stubs);
  - the conformance suite;
  - a written **PX86 implementation spec**: which interfaces to add, how each maps to CDP, and the order;
  - review support.

## The design in one picture

```
Studio: one generic Code Designer                      console packs (loaded only if that console is installed)
 debugger · memory map · cheat tools · scripting ◄──── controller art, cheat formats, CDS-like languages, knowledge
 game view · controllers · storage · accessories        builders, format browsers (PS2 memory card/HDD), extra views
 config screens · console MCP (AI)
        │  Console Debug Protocol (CDP): gRPC, self-describing, any language
        ▼
 PX86 host (C#): ONE CDP server for every core ─► GB GBC GBA NES SNES N64 PS2 (NDS PS1 GC as they land)
 Ps2Emulator (Rust) · PX86-NintendoDS (C#) · adapters for third-party (PINE, GDB stub, libretro)
```

## 1. Console Debug Protocol (CDP)

A shared gRPC contract in its own repo (`console-debug-protocol`), with generated clients for TS (Studio), C# (PX86) and Rust (Ps2Emulator).

**`Target.Describe` makes everything self-describing**, so Studio never hard-codes a console:
- **System and screens:** system id and name; screens (count, size, layout hints; the NDS has two, with touch).
- **CPUs:** each with its ISA id, endianness and register files (groups, names, widths, kinds).
- **The full memory bus tree:** spaces, regions, mirrors and virtual views; see section 5.
- **Devices:** input devices per port, storage slots, expansion and accessory slots.
- **Cheat formats** applied natively.
- **Settings:** a JSON Schema with UI hints.
- **Capabilities:** which services and features are present. The UI greys out missing ones and says why.

**Generic services** take CPUs and spaces as string ids:
- Session and Events; Execution (pause, resume, step, run to, frame advance)
- Breakpoints and watchpoints with conditions
- Memory, including a side-effect-free peek for I/O
- Registers
- Code: disassemble and assemble, which PX86 already has for every CPU
- Media: required screens, frames and audio
- Input, State, Storage, Expansions, Cheats, Search and Snapshots
- Symbols and Modules (OS modules and overlays with load addresses)
- Trace, including I/O access tracing
- Settings

Console-specific depth goes in extra packages (`ps2.v1.Os`, `ps2.v1.Network`), found through gRPC reflection.

**Conformance suite:** a test client run against every server. Describe, frames and input are required; anything `Describe` claims gets tested. This is how unwired breakpoints in a core show up as failures.

**Discovery:** Studio launches the emulator with `--cdp 127.0.0.1:0 --port-file <tmp>`, so the emulator picks a free port and reports it. Running instances also register in `%APPDATA%/ConsoleDebug/<pid>.json` for attaching.

## 2. PX86: one CDP server for every core

The work goes in the PX86 host, mapping to the interfaces the cores already implement, so every real core gets CDP at once.

- **`PX86/CDP/`:** a gRPC server (ASP.NET Core / Grpc.AspNetCore on Kestrel, loopback only) beside PINE. It's enabled by `-cdp` / `--port-file`, and routes to the active `IConsoleBackend` / `IConsoleDebugger`.
- **Host-level features that need no core changes:**
  - **Frames:** taken from `GraphicsSystem`'s output, so the game view works for all cores. This replaces the unimplemented GS-stream opcodes.
  - **Audio:** from `AudioSystem`'s ring buffer.
  - **Save states:** through the backend's slots.
  - **Settings:** `ConsoleSettingsPage` controls (Toggle, Dropdown, Slider, key bindings) converted to the JSON Schema automatically.
  - **Disassemble and assemble:** from `PX86/Assembly`.
  - **Generic cheats:** raw writes and conditionals applied at frame boundaries by the host, using `WriteMemory`, so every core gets cheats without its own engine. Formats like Game Genie, which patch ROM reads, need a small core hook, declared as a capability.
  - **Console list and switch:** mirrors the PINE host extensions 0x80–0x88.
- **Optional richer interfaces each core adopts at its own pace,** each lighting up Studio features for that console:
  - `IConsoleDescription`: register files, the bus tree, screens, input devices.
  - `IConsoleBreakpoints`: breakpoints actually installed in the CPU. This is the first gap to close, core by core.
  - `IConsoleStorage`: memory cards, Controller Pak, HDD.
  - `IConsoleExpansions`: Expansion, Rumble and Transfer Paks, and others.
  - `IConsoleModules`: IOP modules and overlays.
  - `IConsoleTrace`: execution and I/O access tracing.
  - `IConsoleInput`: CDP input injection.
- **Plugin cores enable on-demand install.** Since each console is a DLL, Studio can install the PX86 host once and download **only the cores you want** (for example `PX86.N64Emulator.dll` plus its pack). You never pull every console.
- **PINE stays** for compatibility. The duplicated per-core `IPINE` adapters can later sit on top of the same CDP mapping.
- **PX86-NintendoDS** (the real DS emulator) stays a separate download with its own CDP server, a small Grpc.AspNetCore host over its `EmulatorHost`, `DebugMonitor` and `DebugMemory`. Its existing GS stream on port 28014 becomes `Media.Frames`. The NDS pack points at it, not at PX86's NDS stub.
- **Who builds this:** your partner implements the PX86 (and PX86-NintendoDS) side from the implementation spec and the conformance suite. We review and help with the core-specific parts.
- **Ps2Emulator** serves `consoledbg.v1` beside `ps2debug.v1`. The PS2 pack lists both PS2 emulators (PX86's PS2 core and Ps2Emulator), and the user picks which.

## 3. Console packs (the per-console "debugger extension")

A folder with `console.json` and a JS bundle, loaded by a new Studio pack loader through dynamic `import()`, with `activate(api)` using the existing `platform/` registries. A pack declares:
- **Its id, game file types and workspace extension.**
- **Its emulators:** for example the PX86 core DLL, Ps2Emulator or an adapter, each with downloads, detection, launch arguments and the minimum CDP version.
- **Activation events:** `onWorkspace:n64`, `onOpenFile:*.z64`. Packs for consoles you don't use never load.
- **BIOS and firmware:** names and hashes. These are never downloaded; the user picks them.
- **Contributions:**
  - controller and console art with hotspots;
  - cheat formats (encode, decode, convert, following Code Designer's `ICheatCodeConverter` pattern);
  - CDS-like languages;
  - knowledge builders and data (section 5);
  - format browsers (the PS2 memory card and HDD, N64 Controller Pak notes);
  - extra views (GS viewer, VRAM or IO views);
  - extra MCP tools.

The ISA comes from the emulator over CDP `Code`, so packs don't duplicate assemblers. PX86's assembly library also ships as a small CLI, so cheats and patches can be written with no game running.

## 3b. Console workspaces (one file type per console)

Each console has a workspace file: `.cdps2`, `.cdn64`, `.cdsnes`, `.cdgba`, `.cdnds` and so on. (`.ps2` is avoided because memory cards use it.)

**What it holds:** the console, the chosen emulator, BIOS picks, launch configs, the game, storage and accessory assignments, settings overrides, the controller profile, label sources, cheat lists, the scripts folder and the layout.

**Opening one:**
- activates only that console's pack;
- lays out its views;
- points the console MCP at that target;
- if the console isn't installed, offers to install it.

Packs register their extension with Windows on install and remove it on uninstall.

## 3c. Getting emulators onto the machine

- **Catalog:** a JSON index of consoles, packs, emulators and cores, with releases and sha256 values.
  - PX86 is private, so PX86 entries use releases your accounts can reach: a GitHub token stored like the API key, in Accounts.
  - Public emulators use normal URLs.
- **Consoles view:** like VS Code's Extensions view. Each console is in one of these states:
  - Not installed
  - Installed
  - Found on this machine
  - Update available
  - Needs BIOS

  Its actions are Install, Uninstall, Use existing…, and Set BIOS.
- **On demand:** opening a game or workspace for a console you don't have offers to install that core only.
- **Bring your own:** "Use existing…" accepts a third-party emulator, through an adapter.
- **Uninstalling** removes the console's commands, settings, MCP tools and file associations.

## 4. Generic Code Designer features (built once in Studio)

- **Debugger:** disassembly, registers, breakpoints, stack, console and memory views, all driven by Describe. Launch configurations generalise today's `ps2Emulator.*` settings.
- **Cheat engine tools:** scanner, pointer search, snapshots and diff, cheat list. Formats come from packs; generic raw cheats are applied by the emulator.
- **Scripting:** TypeScript, with typings generated from Describe (`target.memory.read('ee-ram', …)`, `onFrame`, `onBreakpoint`), run in a sandboxed worker. CDS dialects are compiled by their emulators (Ps2Emulator's `ps2 cds`, NdsEmulator's `nds cds`).
- **AI:** one console MCP in Studio's server, with tools generated from Describe plus pack tools. It replaces per-console MCP forks like CodeDesignerNDS's 48 tools; Ps2Emulator's own `ps2 mcp` keeps working.
- **PC later:** a process-attach adapter (x86-64; memory spaces are the process's modules).

## 4b. Controller, storage, accessory and config screens, and the game view

These are first-class editors for every console; Describe and the packs supply the specifics.

- **Controllers:**
  - ports and device type per port (DualShock 2, multitap, N64 pad, Super Scope …);
  - the controller picture: click a button, then press the key or gamepad button to bind it;
  - sticks and dead zones, and a live input test;
  - profiles per console, with overrides per workspace.

  PX86's existing key bindings become the defaults.
- **Storage:** slots from `Describe.storage`: PS2 memory cards 1/2 and the HDD; the N64 Controller Pak; cartridge saves; the DSi SD card.
  - Actions: New (size and format), Choose file, Eject, Swap while running (if the device allows it), Import and Export.
  - Pack browsers: the PS2 memory card (porting MCManager), the PS2 HDD with APA/PFS (porting HddManager), N64 Controller Pak notes.
- **Expansion packs and accessories:**
  - console slots (N64 Expansion Pak, NDS slot 2, PS2 expansion bay, Sega CD/32X);
  - controller accessory slots (N64 Controller, Rumble and Transfer Pak; Dreamcast VMU).

  Each accessory can add storage, settings or memory spaces; for example, the Expansion Pak's RAM appears in the memory map. Each declares whether it can be hot-swapped. A picture shows the slots, and choices are saved per workspace.
- **Config screens:** pages per console from the settings schema (General, BIOS/firmware, Video, Audio, Network, Advanced), plus pack pages where a schema isn't enough (PS2 network/DEV9). Each value shows whether it comes from the console default or the workspace.
- **Game view, for all emulators:** `Media.Frames` is required in CDP.
  - **PX86** streams from `GraphicsSystem` for every core; Ps2Emulator and PX86-NintendoDS stream natively.
  - **Adapters** use the emulator's own frame API if it has one, or else capture the emulator's window (Windows Graphics Capture).
  - **The view** handles multiple screens with layouts, touch, input when focused, scaling, frame advance, screenshots, and recording (PNG, GIF, MP4). Screenshots are also available to the AI.

## 5. Knowledge: map every layer of every console, for every game

### 5a. The full memory map
Each pack's machine description is a tree of everything on each bus:
- RAM, ROM and BIOS, mirrors, and cached and uncached views;
- the virtual views, including the TLB;
- every I/O block;
- device-side memories: GS VRAM, SPU2 RAM, VU memory, N64 RDRAM, the RSP's DMEM and IMEM, SNES VRAM and APU RAM, and so on.

Every I/O register has its width, access type, reset value and description, plus **bitfields** with enum values decoded live. The memory map view shows how much of each region is labelled. Emulators expose all of it through `Describe.memory` and a peek that has no side effects.

### 5b. Label layers, resolved in order
Each label has a layer, its provenance, a confidence, a size and a type. Higher layers win:
1. **User.**
2. **Game:** labels by serial and disc hash, and ELF symbols and DWARF.
3. **Modules and overlays at their runtime addresses:** PS2 IOP modules such as `secrman`, `mcman` and `cdvdman`, using the export/import table scan from `IopModuleLabelizer`, revived on CDP `Modules`; N64 and NDS overlays.
4. **SDK signatures:** like FLIRT, built locally by each user from SDKs they have. Packs ship the builder only.
5. **BIOS / firmware / OS:** keyed by BIOS hash: syscalls, kernel functions and structures.
6. **Hardware:** registers and regions.

### 5c. Types and structures
A C-like type system per pack (structs, unions, enums, bitfields, arrays, linked lists), generated from SDK headers by parsing them with clang. Labels point at types, so thread lists, module lists, DMA chains and GIF packets decode live.

### 5d. Knowledge builders (reproducible, in CI)
They replace the hand-run PowerShell regexes.
- **Hardware truth comes from our own emulators:** PX86 cores and Ps2Emulator emit their register and bitfield maps from source.
- **Other sources:** the full PS2SDK (all IRX exports; headers for types), PCSX2 as a cross-check, and documentation such as n64brew, psx-spx, GBATEK and fullsnes.
- **Output:** a versioned SQLite knowledge database per pack, stamped with each source's commit.

### 5e. Finding what nobody has mapped (the MagicGate workflow, made general)
- **I/O access tracing:** "every instruction touching the CDVD S-command registers."
- **Call tracing across modules:** imports, cross-references and call graphs.
- **Naming as you go:** findings become labels, stored as JSON in the workspace's `labels/` folder and shared through git, with "Add label source…" pointing at a folder or a git URL.
- **AI:** the console MCP gets `lookup`, `whats-at`, `who-touches` and `name-this` tools, so Claude proposes names with evidence.

## Phases (each ends in something usable)

1. **CDP v1 (us):**
   - the proto (with screens, frames, input, storage, expansions, settings, modules and trace from the start);
   - generated C#/TS/Rust clients;
   - the conformance suite;
   - the **PX86 implementation spec** handed to your partner.

   Ps2Emulator serves `consoledbg.v1` first, so Studio has a reference target while PX86 is being built.
2. **PX86 host CDP server (partner):** all real cores (GB, GBC, GBA, NES, SNES, N64, PS2) get Describe (from `IConsoleDebugger`), memory, registers, disassembly, frames, audio, states and settings, with no core changes. The conformance report lists each core's gaps, such as unwired breakpoints.
3. **Studio on CDP:**
   - console workspaces, launch configs and the game view;
   - controller, storage, accessory and config screens;
   - the debugger and memory map views.

   Usable for every PX86 console at once.
4. **Pack loader, Consoles view and catalog:** core DLLs installed on demand, private-release auth, and file associations. The first packs are PS2, N64 and SNES (art, formats and storage browsers).
5. **Core depth (partner), core by core:**
   - breakpoints wired into each CPU;
   - `IConsoleDescription`, storage, expansions, modules and trace;
   - generic cheats in the host;
   - PX86-NintendoDS gets its own CDP server; PS1 and GameCube follow as they land in PX86.
6. **Knowledge:**
   - builders for PS2 first (Ps2Emulator and PX86 register maps, the full PS2SDK, BIOS maps per hash, revived IOP module labelling, I/O access tracing);
   - then N64, SNES and GBA;
   - the local signature builder.
7. **Generic tools:** the cheat engine, TS scripting and the console MCP. CodeDesignerNDS retires into the NDS pack.
8. **Adapters** for third-party emulators (PINE, GDB stub, libretro), each with the game view through window capture.

## Critical files
- PX86:
  - `PX86/System/GameConsole.cs` (`IConsoleBackend`, `IConsoleDebugger`)
  - `PX86/Program.cs` (registration, CLI flags)
  - `PX86/PINE/*` (opcode set to mirror)
  - `PX86/Assembly/*` (disassemblers and assemblers)
  - `GraphicsSystem`, `AudioSystem` and `System/Settings.cs`
  - per core: `Debugger/DebuggerWindow.cs`, `Settings/Settings.cs`, `HWController/*`
- Ps2Emulator: `proto/ps2debug.proto`, `crates/debug/src/{space,registers}.rs`, `crates/debug-server`, `crates/frontend/src/args.rs`.
- Studio:
  - `web/src/platform/{contributions,configuration}.ts`
  - `web/src/contrib/index.ts` (pack loader)
  - `server/src/main.ts` (pack and catalog routes, installer)
  - `web/src/contrib/chat/chatService.ts` (console MCP)
  - `web/src/platform/fileDialog.ts`
- Code Designer, as the source of features to port:
  - `tools/scripts/Build-*.ps1` (becoming builders)
  - `CodeDesigner.Ps2.LabelManager`
  - `IopModuleLabelizer` (at `ca816e5^`)
  - `CheatEngine/CheatConverter`, `MCManager`, `HddManager`
  - `client/vscode/src/shared/memoryRegions.ts`
- CodeDesignerNDS: `CodeDesigner.Nds.Bridge/Pine/PineClient.cs` and its MCP tools, both to be folded into the NDS pack.

## Verification
- **Conformance:** the conformance suite runs against PX86 for every real core, and against Ps2Emulator. The report shows, per core, what passes and what's missing.
- **One UI for all:** the same Studio build, with no per-console code outside packs, plays and debugs a GB, an SNES, an N64 and a PS2 game in PX86:
  - frames in the game view;
  - memory and registers from Describe;
  - disassembly per CPU;
  - save state round-trips;
  - settings pages from the schema.
- **Install on a clean profile:**
  - opening a `.cdn64` workspace offers to install the PX86 host plus the N64 core only;
  - uninstalling removes its commands, settings and MCP tools.
- **Storage and accessories:**
  - a PS2 memory card swaps in slot 1 while running, and an HDD image is created and attached;
  - adding the N64 Expansion Pak adds its RAM to the memory map;
  - the Controller Pak shows as storage.
- **Knowledge:**
  - the PS2 memory map covers SPU2, CDVD, DEV9, GS VRAM and EROM, with coverage per region;
  - I/O bitfields decode live;
  - `secrman` / `mcman` are labelled at their runtime addresses in two games;
  - locally built signatures label a game that has no labels;
  - builders are reproducible.
- **Scripting and AI:**
  - a TS "freeze value" script works on SNES and PS2;
  - Claude reads memory, sets breakpoints and takes screenshots on whichever console is attached, through the console MCP.
