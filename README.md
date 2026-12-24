# Code Designer Studio

A game hacking and debugging workbench for consoles, built to look and work like VS Code: title bar with menus and
command centre, activity bar, side bar views, editor groups with tabs and splits, a bottom panel with Output and
integrated terminals, a status bar, the command palette and keybindings, with Claude in the chat working in the
emulator beside you.

**The app is `native/`**, a Windows program in Rust drawn with GPUI: [native/README.md](native/README.md) says what it
does and how to build it. `web/`, `server/` and `desktop/` are the build before it (React in a browser or a WebView2
window, with a Node host). They still run, but new work goes into the native app.

Each console comes from a pack (`packs/`): PlayStation 2 ([Ps2Emulator](../Ps2Emulator)), Nintendo DS
(NdsEmulator), Xbox (XboxEmulator), and Game Boy, Game Boy Color, Game Boy Advance, NES, SNES, Nintendo 64,
PlayStation and GameCube (PX86). Studio drives every emulator through the same debug protocol.

It replaces the Code Designer VS Code extension one feature at a time. The extension carries a lot that only made
sense for PCSX2; here each feature is rebuilt cleanly against the emulators' own debug servers.

## What works

This lists both builds; "(native)" marks what only the native app has.

- **Files:** open a folder (Explorer tree, watched for changes), new/rename/delete, quick open over the
  workspace's files (Ctrl+P), a path-typing open/save dialog.
- **Editing any file:** Monaco, VS Code's own editor: syntax highlighting for its languages, find/replace,
  multi-cursor, folding, minimap. Save, Save As, Save All, Revert, auto save, unsaved-changes prompts, the
  "file is newer on disk" check, files changed outside reloaded. Encodings (UTF-8, UTF-8 with BOM, UTF-16) and
  line endings are kept; the status bar shows and changes them, the indentation and the language.
- **Previews:** Markdown (live, code blocks highlighted, relative images and links), images, and a hex view
  for binary files.
- **Settings:** a Settings editor like VS Code's (search, `@modified`, a control per type, reset) over the user's
  `settings.json` (in `%APPDATA%\CodeDesignerStudio`), which opens in the editor with completions and checks.
- **Terminals:** PowerShell, Command Prompt and Git Bash in the panel, starting in the open folder.
- **AI chat** (secondary side bar, Ctrl+Alt+I): Claude works in the open folder through Claude Code, run on this
  machine with your own Claude Code sign-in, or with an Anthropic API key. Replies stream in as Markdown; each
  tool call is a card (diffs for edits, output for commands); edits and commands ask first (Allow / Always Allow /
  Deny). Connected to an emulator with an MCP server (Ps2Emulator, NdsEmulator, XboxEmulator), it also gets that
  emulator's debugger tools. Chats are saved and resume.
  Assembly, listings and memory are coloured as in the Disassembly, and listings, cheats and labels show as cards.
- **ChatGPT and Gemini in the chat** (native): pick who answers under the input. ChatGPT runs OpenAI's Codex CLI with
  your ChatGPT sign-in or OpenAI key; Gemini runs Gemini CLI with a Gemini API key. Both get Studio's tools, and ask
  before edits, commands and writes to the game as Claude does. Sign in on the Accounts page (`native/README.md`).
- **Claude uses the workbench as you do:** every chat gets Studio's own MCP server (`studio`,
  `server/src/mcp/studio.ts`), whose tools run in the Studio window used last: `ui_state` (editors, side bars,
  panel, what is open on top, the emulator), `ui_snapshot` (the visible UI as an outline, every control numbered),
  `ui_click` (right and double clicks too), `ui_type`, `ui_key` (shortcuts go through the keybindings),
  `ui_hover`, `ui_scroll`, `ui_select`, `ui_commands` and `ui_run_command`, `ui_open` (a file, a memory dump, or
  Disassembly or Memory at an address), `ui_close` and `ui_wait`. Each action answers what it changed.
- **Follow AI** (`chat.followAi`, on by default): while Claude works in the emulator, Disassembly and Memory go
  to the addresses it disassembles, reads, writes, or sets breakpoints and watchpoints at.
- **Chat edits and checkpoints:** each turn that changed files ends with a "N files changed" card: Keep or Undo
  each file or all, and click a file for a diff of Claude's changes (Keep / Undo in its title bar). Hovering your
  message offers Restore, which puts every file Claude changed since then back as it was.
- **It reads as Claude's own apps do:** replies fade in word by word; Copy, Edit and Restore show on a message under
  the mouse, Copy and Retry under a turn; a button leads back to the end after scrolling up. The arrow keys choose
  among what / and @ suggest.
- **In the chat:** Claude's plan (TodoWrite) as a checklist, its thinking (collapsed), hook runs, time and tokens
  per turn; code blocks have Copy, Insert at Cursor and Run in Terminal. All its text, tool
  calls and their results included, is selected with the mouse and copied with Ctrl+C. Add Context attaches workspace files, the
  selection or the current file. The tools picker turns tools (built-in and each MCP server's) off for new
  messages (`chat.disabledTools`).
- **As Claude Code does:** images pasted or dropped on the input go to Claude as images and show in your
  message; images in tool results (an emulator screenshot, a picture Claude reads) show in the tool's card, and
  any image opens full size (copy or save it there). A message sent while Claude works waits in a queue and goes
  when the turn ends (Cancel takes it back); Esc stops Claude. Claude's questions (AskUserQuestion) come as
  choices to pick, or answer in your own words; a plan finished in plan mode shows with Approve, Approve and
  Accept Edits (both leave plan mode), or Keep Planning with what to change.
- **Token usage:** the chat header and status bar show how full the context is (warning from 75%); each turn
  shows tokens in (and how much came from cache), out and the context after it; each tool card shows about how
  many tokens its result added. Token Usage (the chat's dashboard button) breaks the context down as Claude
  Code's `/context` does: system prompt, tools, each MCP server's tool definitions (loaded or deferred, per
  tool), memory files, skills and the conversation; then this chat's turns, the tools whose results were
  largest, the session's tokens and cost per model, and the Claude plan's rate limits.
- **Emulators (Run and Debug, Ctrl+Shift+D):** Studio drives any emulator that speaks the Console Debug Protocol
  (`server/proto/consoledbg`, from the console-debug-protocol repository): Ps2Emulator, NdsEmulator, XboxEmulator and
  PX86. Launch configurations (Settings → Emulators, like VS Code's launch.json, with `${config:…}`, `${pickFile:…}`
  and `${portFile}`) start one; Attach connects to one already running. The Run side bar shows what the target
  describes (its CPUs and their program counters when paused, every memory space, screens, controller ports, storage)
  with Pause (F6), Continue (F5), Step Over/Into/Out (F10/F11/Shift+F11) and Stop (Shift+F5). The Game view streams
  the screen, with the keyboard as the first controller while it has focus (arrows, X C Z S, Q E 1 3, Enter, Right
  Shift; `console.keyboard` changes them). Emulator output goes to the Emulator output channel.
- **Debugger:**
  - **Disassembly editor:** any CPU's code as the emulator disassembles it. It follows the program counter, and you
    can click the margin (or press F9) for breakpoints, click a branch target to go there (with Back), and right-click
    for Run to Here. When a breakpoint, watchpoint, exception or Run to Here stops the emulator, Disassembly comes
    forward at the program counter of the CPU that stopped and follows it again (`debug.focusEditorOnBreak`). Go To,
    Set PC and branch targets refuse an address the CPU cannot have or where its bus maps nothing, before the emulator
    is asked. Search's byte, string and reference modes read the whole range raw in one request
    (`/api/console/read`); on the DS, RAM and ROM regions are searchable. The CodeDesigner dragon shows faintly
    behind the listing, as in Code Designer.
  - **Memory editor:** any memory space as hex and text, including 4 GiB address spaces. It has Go to, Live refresh
    while running, typed edits in writable spaces, highlights for changed bytes, u8/u16/u32 at the cursor, and
    break-on-read/write from the context menu.
  - **Memory Diff** (the diff button on Memory Map, or the command): compare a snapshot with memory now or with
    another snapshot (compared in the emulator, which keeps the snapshots), or a dump file with memory or another
    dump. Changes show as hunks of changed words with both sides' values, the difference (and as floats), and what
    each side disassembles to; filter by address range, open a hunk in Memory, or copy side B's words as raw cheat
    codes.
  - **Cheat Scanner** (the search button on Cheats, or the command), as Cheat Engine's: First Scan for a value
    (integers of 1 to 8 bytes, signed or not, in decimal or hex; floats; text; byte patterns) or an unknown one in
    any memory space and range, then Next Scan (changed, unchanged, increased, decreased, by an amount, or a value)
    until few are left, with Undo. It runs in the emulator (CDP Search), so memory never leaves it. Results show their
    value now beside the last scan's; write a value to one or many, open one in Memory, copy them as raw cheat codes,
    or find pointer chains that lead to one.
  - **Memory dumps** (Run: Open Memory Dump…): a dump (EE RAM is 32 MB from 0) becomes a CPU and a memory space
    of its own, so Disassembly, Memory, the hex strip, Go To, search, references, labels (the EE's) and the Address
    Editor work on it as on live memory, with or without an emulator running: it is read in ranges, disassembled by
    the emulator's own disassembler (its `disasm` command when none is running), and edits in Memory are written to
    the file. Dumps stay open across restarts until closed (Close Memory Dump…).
  - **Run side bar:** Registers (per CPU and group, changes since the last pause highlighted, double-click to edit),
    Breakpoints (enable, hit counts, remove), and the Memory Map (every space and its regions, opening in Memory).
- **Packet Viewer** (Run → Packet Viewer), as Code Designer's: capture Ps2Emulator's network adapter (its
  `ps2debug.v1.Network` service, which the server proxies as `Network`) or open a `.pcap`, and read each packet as a
  table row, a layer tree and its bytes, with what it is for. It knows a PS2 game's way online: DHCP, DNS (the DNAS
  gateway), DNAS's TLS handshake, and SCEA's Medius servers (MUIS, MAS, MLS, NAT, DME) with their SCERT records,
  Medius lobby messages, DME object traffic and SOCOM II's game messages; a flow bar counts packets per server.
  Session Keys reads RC4-encrypted SCERT records (each record's hash confirms the key). The Composer builds any of
  those messages into a captured frame (fields by name, encrypted with a session key if you like, checksums fixed)
  and injects it to the PS2 or sends it from the PS2. The server ports follow `network.serverPorts`; the Medius
  tables are generated from Code Designer's multiplayer server (`web/scripts/gen-medius-tables.mjs`).
- **PS2 Online** (the PS2Online repository's, in the native app only: `native/README.md`): the private online servers (DNS,
  DNAS, patch, MUIS, MAS, MLS, NAT, DME), an extension pack set up under Settings → PS2 Online: DNAS certificates and
  captured packets, the data folder (Code
  Designer's multiplayer server's `server-data.json` carries over), the universe's name and news, and its rooms and
  games. The Online Servers screen shows each server's state and traffic and who is online; their log is the PS2
  Online output channel.
- **Debug Commands** (the Debug Commands command), as Code Designer's Debug page: the scripts in your Mods folder's
  `debug-commands.json` (bots, lobby tools, memory pokes, mod installers) as cards, each run in a new terminal with
  one click; search, categories, add, edit, import and export. Scripts reach the game through the Code Designer
  Bridge (`127.0.0.1:8765`, Code Designer's PCSX2 bridge protocol), which Studio serves for the emulator it is
  connected to, so they run unchanged. Settings → Console: Code Designer Bridge turns it off.
- **Console Setup** (gear in the Run side bar or the Game view), built from what the emulator describes:
  - **Controllers:** each port's device, and every control bound to a key or a gamepad button/stick (click, then
    press). A live test lights up as you press. Bindings are kept per console and port; the defaults fit every pad.
    When the console's pack has a picture of the controller (PS2, Xbox, DS, N64, SNES), each control is a dot on it
    that lights up while pressed (sticks move); click one, then press a key to bind it.
    In the Game view the keyboard plays port 1, and gamepad n plays port n.
  - **Memory Cards & Storage:** each slot's medium, with New (a fresh card), Insert, Eject and Save Now, swappable
    while playing. Ejecting saves a card to its own file, and Stop saves every card before ending the emulator.
    Where the emulator keeps cards as folders (Ps2Emulator, as PCSX2's folder cards), New Folder… and Insert
    Folder… use a folder of saves instead; a workspace's card without a file extension is created as one. A hard
    disk slot's New… asks the size (images are sparse: they take room as written).
  - **Accessories** (expansion paks and add-ons) for emulators that report them. Ps2Emulator's expansion bay takes the
    network adapter, with or without its hard disk; the disk's image is then chosen under Memory Cards & Storage.
    Changes apply when the game next starts.
- **Settings per console:** Settings has a section for each console under Consoles (Game Boy … PlayStation 2, Super
  Nintendo, Xbox): where its emulators are, and everything set for that console before it starts. PlayStation 2
  holds Ps2Emulator, PS2 Online and the Packet Viewer's ports; Xbox holds XboxEmulator's.
- **Ps2Emulator settings:** Memory Card 1 and 2 (an image or a folder card, as PCSX2's), Network (plugs in the
  network adapter, `--network`) and Hard Disk (an image for it, `--hdd`) go on every launch. Launch arguments
  take `${configFlag:<setting>:<flag>}`, the flag when a checkbox setting is on.
- **XboxEmulator settings:** the flash BIOS (needed to boot), the MCPX boot ROM, the EEPROM (needed with a retail
  BIOS), the hard disk (an `.img`, or xemu's `.qcow2`) and how much RAM the console has.
- **Consoles (console packs):** each console comes from a pack (`packs/<id>/console.json`, see
  `docs/console-packs.md`): its game files, firmware, the emulators that run it and how they start. The Consoles
  view lists them with each emulator's state; a pack's page has Use Existing… (where its emulator is on this
  machine), Enable/Disable, and New Workspace. Install from Folder… adds a pack, and an installed pack can be
  uninstalled. A pack's script loads only once its console is used (an emulator for it connects, one of its
  workspaces opens, or a file it handles opens).
- **Installing emulators:** the emulator catalog (`catalog/catalog.json`, plus any in `console.catalogs`) says
  where each emulator is released. A pack's page has Install, Update and Uninstall, shows emulators found on this
  machine (Use This), and Check for Emulator Updates marks consoles with a newer release. Downloads are checked
  against their published SHA-256. Private releases (PX86) use the GitHub sign-in in Accounts (a saved token, or
  the GitHub CLI's). Starting a workspace whose emulator is not set up offers to install it or point at it.
- **PS2 memory cards** (the PS2 pack): a `.ps2` card opens as its saves, with their titles, sizes and dates,
  and each save's 3D icon turning and animating as the PS2 browser shows it (the selected save's lit icon over its
  own background, with its copy and delete icons when it has them, and its files). Folder cards as PCSX2 keeps them
  (a folder of save folders; Open Memory Card Folder…, or double-click one in the Explorer) open the same way,
  their `_pcsx2_index` times kept. Export as `.psu`; Import Save… takes `.psu`, `.max` (Action Replay Max),
  `.cbs` (CodeBreaker), `.sps`/`.xps` (SharkPort, X-Port) and `.psv` (PS3), Import Folder… a folder of a save's
  files, and save files or folders dropped on the editor. Delete, and Format for a blank card. Console Setup's
  Browse opens the card in a slot (saved first); a change to a card an emulator holds saves and ejects it, makes
  the change and puts it back. Pages are written with the ECC the
  PS2 computes.
- **PS2 hard disks** (the PS2 pack): an HDD image (`*hdd*.raw`, or Open Hard Disk Image…) opens as its APA
  partitions, installed games with their 3D icons and titles from the partition header; a partition shows its
  header files (system.cnf, icon.sys, list.ico, del.ico) and its PFS folders and files, and saves kept on the disk
  show their icons. Files, folders and header files export; the image is read in ranges, so its size does not
  matter. Read only.
- **Cheat Archive** (Run and Debug's library button, or the command): folders of old cheat text files, as Code
  Designer's cheats editor kept them: the CheatCodeArchive's `Database` folder (each subfolder a database:
  CodeBreaker, GameShark, Xploder, CMP…) or any `.txt` collection (Cheat Archive Folders setting). Games are named
  and shown with their covers by the serial in the file's name or header; search by title or serial, or jump to the
  running game. A file opens as its folders of cheats with credits and codes (pick some, Copy, or Add to Cheat List
  for the running game) or as text to edit and save in its own format (CMP `.CMP.txt`, Code Designer's
  `[--SectionStart:…--]`/`[Name]`, or plain name-and-codes). New File… starts one for a game.
- **Game Compatibility** (Run and Debug's checklist button, or the command), per console (it opens on the running
  one): every game in the console pack's game list, and any tested or added there (Add Game…), with its box cover,
  and our own compatibility for it: Nothing, Intro, Menus, In-game, Playable or Perfect, notes, and when and with
  which emulator and version it was tested. Filter by status or region, search titles and serials; the running game
  comes first. Each console's list is saved in its pack (`packs/<id>/compatibility.json`), so it ships and is shared
  through the repository.
- **Snapshot Manager** (Run and Debug's camera button, or the command), as Code Designer's: snapshots of the
  running game saved on disk (a folder each under the workspace's `snapshots/<serial>/`, or the user data folder
  without a workspace): the chosen memory (EE RAM, scratchpad and IOP RAM by default) as `.bin` dumps, the
  screen, the frame, and notes. Each one can be restored into the emulator, compared with memory now or another
  snapshot in Memory Diff, opened as a memory dump in Disassembly, renamed or deleted. **Address History** reads
  one address (as a CPU sees it) in every snapshot, oldest first, with what each value disassembles to and where
  it changed, and the value now; Disassembly's right-click menu opens it at a line, and the address editor's
  History tab lists the saved snapshots too.
- **Controller** (Run and Debug's gamepad button): the console's controller, live: click to press, Shift-click to
  hold, drag the sticks. Build Joker picks a button combination, finds the game's pad word and writes the
  activator code. The panel button on its toolbar (or F11) hides the Joker panel, so only the controller shows
  while playing.
- **Debug toolbar** (native): while an emulator runs, VS Code's floating toolbar sits over the editor tabs with
  Continue/Pause, Step Over, Step (one instruction), Step Out, Reset, Controller and Stop; drag its gripper sideways
  and it stays there (`debug.toolBarLocation`: floating or hidden). The Run view's Emulator card is grey while
  idle, green while running, red while paused and amber while an AI is at work (the chat, or an agent using
  Studio's tools). Output follows its last line until you scroll up or select in it; a click on its last
  line, switching channel or coming back to the window follows it again. Its text copies with Ctrl+C or its menu.
- **Cheats** (native): the Run view's Cheats pane takes raw codes or Code Designer Script, compiles them with the
  emulator's own compiler (`ps2 cds compile - --json`) and sends them once or to its cheat engine. The Cheat Manager
  keeps a game's cheat lists (`cheats/<serial>/<list>.json` in the open folder, or Studio's folder with none open,
  the web build's files): tick, name, section, source compiled as you type, notes; Compile, Send, Save .bin.
  Codes in a device's own format are recognised and read first: PS2 CodeBreaker v1/v7, Action Replay v1/v2/MAX and
  GameShark/Xploder codes become raw codes; DS codes are written in the format the emulator's engine runs.
- **Convert Cheat Codes** (native, Cheats: Code Converter): the web build's converter, with the packs' formats
  ported to Rust (`native/src/contrib/console/cheat_formats/`, registered in `platform::cheats`): every PS2 format
  omniconvert knows, Action Replay DS / CodeBreaker DS / raw, and the Xbox's raw codes. Auto-detect, Swap, the
  formats' options, Copy and Open in Editor; checked against the same omniconvert and cb2util vectors.
- **Code Designer Script files** (native): `.cds` files are highlighted and checked by the emulator's compiler a
  moment after typing stops (errors and warnings under the text). CDS: Compile writes the codes to the CDS output;
  CDS: Apply checks the script's asserts, puts its codes in the cheat engine and sets its breakpoints and
  watchpoints. Languages like this register through `contributions::register_text_language`.
- **Snapshots and Memory Diff** (native): the Snapshot Manager (Run view's camera button) takes snapshots of the
  running game (the chosen memory, the screen, the machine state) into the web build's `snapshots/<serial>/`
  folders, restores, renames, notes, deletes and compares them, and reads one address in every snapshot (Address
  History). Memory Diff is Code Designer's GitHub-style diff: side A and B (memory now or a snapshot) and a range,
  16-byte rows in hunks with context and expanders, unified or split, bytes (with text) or words, a hunk navigator
  and diffstat; a hunk's changed words copy as codes.
- **Cheat Scanner** (native, Run: Cheat Scanner): first scan / next scan in the emulator (CDP Search) for integers,
  floats, text or byte patterns, results with live values, write a value, copy as codes, pointer chains.
- **Access Trace** (native, Run: Access Trace, or Trace Accesses on a Memory Map row): records which instructions
  load and store in chosen ranges (the emulator's Trace service), listed with the CPU, PC, function, register and
  value.
- **Extension packs** (native, the Consoles view): a pack with an extension.json turns on a feature Studio has that is
  no console's, with its settings, file types and MCP server. The first is the Map Editor (`packs/map-editor`), for
  the maps of the SOCOM games and others: a program of its own (FatalityDevelopment/MapEditor), also built in here.
- **Console packs** (native, the Consoles view): packs are read from disk at run time, never compiled into Studio:
  the repository's `packs/` folder, and packs the user installs (Install from Folder copies a pack folder into
  `%APPDATA%\CodeDesignerStudio\packs`, taking the place of the repository's with its id). A pack's console.json gives the console's launch configurations, emulators, settings, game list, cover source and
  controller pictures at run time. The view shows where each console stands; an emulator whose set path is gone
  runs from the copy Studio finds (Studio's install of it, `Desktop\<Emulator>\bin`, or PATH). Details, Enable /
  Disable, Uninstall and Set Path on each pack.
- **Token Usage and Agents & Skills** (native, the chat's title bar): Token Usage asks Claude Code what fills the
  chat's context (its /context and /usage over the control channel) and adds up each turn and tool result; the
  context meter sits in the chat header and the status bar. Agents & Skills lists and creates agents, skills,
  commands, CLAUDE.md files and hooks for you and for the open folder, with Claude Code's built-in ones read-only.
- **Game artwork:** the Run view shows the loaded game's box cover and title (from the pack's game list when the
  emulator gives only a serial). Covers come from your own artwork folder for the console when you name one
  (Settings > Emulators > Artwork Folders; images named by No-Intro title or by serial, matched against the game
  file's name, its serial or its title), else from PX86's game database by serial (the server's `/api/art/gamedb`
  asks its API, `PX86_GAMEDB_URL` to point it elsewhere), else from the pack's cover source; downloaded covers are
  fetched once and kept.
- **Code Designer Script** (`.cds` files, the Cheat Manager and code entry): scripts compile with the emulator of
  their console (`<program> cds check|compile - --json`, through `/api/console/cds`), so the editor's diagnostics and
  Apply match what the emulator builds. A `.cds` file opens in the script editor. Three dialects, each with its own
  highlighting and completion: the PS2's (R5900, Ps2Emulator's `ps2 cds`), the DS's (ARM and Thumb, `cpu arm9|arm7`,
  `freeze`/`cond`/`timer` cheats, NdsEmulator's `nds cds`, from Code Designer NDS) and the Xbox's (x86 in Intel
  syntax, `dword ptr` sizes, `setreg`, `mem`, `pointer`, `if`/`while`/`repeat`, functions, `freeze`/`cond`/`timer`;
  XboxEmulator's `xbox cds`). A script's own lines pick its dialect (`thumb`, `cpu arm7`, `$v0`, a 32-bit register or
  a `ptr` size), else the open workspace's or the connected console. Apply checks the asserts (`== != < >`), sends the
  codes to the emulator's cheat engine (`ps2-raw`, Action Replay DS codes as `nds-ar`, or `xbox-raw` on the Xbox's
  `x86` CPU) and sets breakpoints and watchpoints on the script's CPU. On the DS a cheat may be a script or plain
  codes in any of the pack's formats.
- **Convert Cheat Codes** (command palette): paste a code list, and it is converted between the console's formats,
  keeping titles and descriptions; Auto-detect recognises the format, Swap converts back, and formats that need it
  ask for options (AR MAX game id and region, GameShark key, Action Replay seed). The PS2 pack converts device to
  device between every format omniconvert knows: raw codes for each device, Action Replay v1/v2 and MAX,
  CodeBreaker v1+ and v7 (with or without the key line), GameShark/Xploder v3-v5. It is ported from omniconvert and
  cb2util and checked against both: 144 conversions made by omniconvert's own code, and cb2util's test lists.
  The Xbox pack's raw codes (`xbox.raw`: CodeBreaker's raw layout on the CPU's linear addresses) are recognised by
  Auto-detect, and Memory Diff's Copy as Codes writes them for the `x86` space.
- **Opening workspaces from Windows:** with Open workspace files with Studio (bottom of the Consoles view, or
  `console.fileAssociations`), every enabled console's workspace type (.cdps2, .cdn64 …) opens in Studio when
  double-clicked. It is registered for your Windows account only (no administrator), follows packs being enabled or
  disabled, and is taken back when turned off. The file goes to the Studio tab used last; if Studio is not running,
  `server/src/open.ts` starts the server and opens Studio in the default browser.
- **Console workspaces:** one file per game, with an extension per console (`.cdps2`, `.cdn64`, `.cdsnes`,
  `.cdnes`, `.cdgba`, `.cdgbc`, `.cdgb`, `.cdnds`, `.cdps1`, `.cdgc`, `.cdxbox`). Each holds how the emulator
  starts, the game, BIOS and firmware, the memory cards and other media, controller bindings, and the editors to open.
  Paths inside the workspace's folder are kept relative, so a workspace can live in git with its cards.
  - New Console Workspace… (Run side bar) asks for the console, the name, the game and the firmware.
  - Opening one shows it as a form (Edit as JSON for the text) and makes it the workspace F5 starts.
  - Start launches the emulator, inserts the workspace's media (creating cards that don't exist yet) and opens
    its editors.
  - Save Current Setup writes the cards in the slots and the open editors back into the file.
  - While a workspace is open, controller bindings changed in Console Setup are saved into it.
- **Claude in the editor and terminal:** right-click code for Claude: Explain / Fix / Write Tests / Add
  Documentation / Review / Add Selection to Chat; Ctrl+I asks about the selection; the terminal's context menu has
  Ask Claude about Selection.
- **Models:** the chat's picker lists Claude Code's models with the exact model each runs (Opus ·
  claude-opus-5-5), and only the effort levels that model supports; the chat header shows the model in use and
  its MCP servers' status.
- **MCP Servers:** Claude Code's servers by scope (user, this folder private, this folder shared) plus the connected
  emulator's own (Ps2Emulator, NdsEmulator, XboxEmulator), each checked live (connected with its tools, failed with
  why, needs sign-in); Add Server registers a local command or a URL in Claude Code's configuration; Remove.
- **Agents & Skills:** Claude Code's agents, skills, slash commands and CLAUDE.md files for you and the open
  folder (built-in and plugin ones read-only), new ones from a template, edited in the editor; the chat runs as an
  agent and offers skills and commands as `/name`. The Hooks tab lists and adds Claude Code hooks (event, tool
  matcher, command, timeout) in the user, project or local settings file.
- **Accounts** (activity bar): Claude Code's sign-in status with Sign In / Sign Out, the API key (kept by the local
  server, shown masked), and which one the chat uses. **More than one Claude subscription:** Add Another Claude
  Account gives an account a Claude Code configuration folder of its own (`CLAUDE_CONFIG_DIR`, in Studio's user data
  folder), so each keeps its own sign-in. Your agents, skills, commands and plugins are shared with it, and it starts
  with a copy of your settings. Sign In can pre-fill the account's email; if the browser is signed in to another
  Claude account, open the sign-in link in a private window. The chat's account picker switches between them (a chat
  moved to another account starts a new Claude conversation, since each account keeps its own).
- **Discord presence** (the Windows app), as Code Designer's: your Discord status shows the console you are debugging
  ("PlayStation 2"), the game it runs or Idle, "AI is working" while Claude works in the chat, and the game's box
  cover (from its pack's cover source) as the picture, or the Code Designer logo when there is none. Discord can be
  started before or after Studio. `discord.presence` turns it off; `discord.applicationId` shows it as another Discord
  application (Code Designer's by default); `discord.showLogo` puts the logo small beside a cover too. The logo is the
  application's `code_designer` art asset.

## Layout

```
native/   Rust + GPUI: CodeDesignerStudioNative.exe, the app. It also uses packs/ and the protocol in server/proto
web/      React 18 + TypeScript + Vite: the workbench (no UI framework; VS Code's codicons and theme tokens)
server/   Node: the local host. Files, terminals (node-pty over WebSockets), the chat (Claude Code), Studio's MCP
          server, the emulators (launch, the debug protocol, the Code Designer Bridge), packs, artwork, and the app
desktop/  Rust: CodeDesignerStudio.exe, the workbench in a WebView2 window (wry + tao), starting the server
packs/    Console packs: one folder per console (console.json, its script, art, game list), and extension packs
          (extension.json); see docs/console-packs.md
catalog/  Where each emulator is released, for Install and Update
docs/     The console pack format and the multi-console plan
```

### web/src

| Folder | What |
|---|---|
| `base/` | Signals (state), storage, icons (`Codicon` for the chrome, `LucideIcon`: Code Designer's own icon table) |
| `platform/` | The registries features plug into: commands, keybindings, contributions (view containers, views, editor types, menus, status items), output channels, notifications, quick input, context menus |
| `workbench/` | The parts (title bar, activity bar, side bar, editor area, panel, status bar), the layout and the editor-group model |
| `contrib/` | Features. Each registers itself in `contrib/index.ts`: Explorer, Files (Monaco editors, saving, the hex view), Markdown, Settings, Output, Terminal, Keyboard Shortcuts, Welcome, Console (Run and Debug, the debugger's editors, cheats, CDS), Packs, Network (Packet Viewer), Online, Debug Commands, Cheats (Convert Cheat Codes), Chat, UI Control (Studio's MCP tools, Follow AI), MCP, Agents & Skills, Accounts, Presence (Discord) |

### Adding a feature

A feature is a folder in `contrib/` with an `activate…()` that registers what it adds, like a VS Code extension's
`contributes`:

```ts
registerViewContainer({ id: 'debug', title: 'Run and Debug', icon: 'debug-alt', location: 'sidebar', order: 2 });
registerView({ id: 'debug.memoryRegions', containerId: 'debug', name: 'Memory Regions', order: 0, render: () => <Regions /> });
registerEditorType({ typeId: 'memory', render: input => <MemoryEditor region={input.resource} /> });
registerCommand({ id: 'debug.pause', title: 'Pause', category: 'Debug', run: pause });
registerKeybinding({ key: 'f6', command: 'debug.pause' });
registerConfiguration({ id: 'debug', title: 'Debug', order: 60, properties: {
  'debug.memory.bytesPerRow': { type: 'integer', default: 16, enum: [8, 16, 32], description: 'Bytes per row in memory views.' },
} });
```

Open an editor with `openEditor({ typeId: 'memory', resource: 'ee-ram', title: 'EE RAM', icon: 'chip' })`.

## Running

The app: see [native/README.md](native/README.md#build). The rest of this section is the web build.

Node 23.6 or later (the server runs its TypeScript directly).

```powershell
cd server; npm install; npm start        # http://127.0.0.1:5181, terminals
cd web; npm install; npm run dev         # http://127.0.0.1:5180, proxies /api to the server
```

Or `npm run build` in `web/` and open the server's address alone.

### As a Windows app

`desktop/` builds `CodeDesignerStudio.exe`: the workbench in its own window (WebView2, the Edge engine Windows 11
ships with; no .NET and no browser tab). It starts the server (`node server/src/main.ts --port 5181`) unless one is
already running, and stops the one it started when the window closes. Build the workbench first.

```powershell
cd web; npm run build
cd desktop; cargo build --release        # target\release\CodeDesignerStudio.exe
```

It finds Studio from where it is (inside the checkout, any folder below it), else the checkout it was built from, or
`CODE_DESIGNER_STUDIO_ROOT` when set.
`CodeDesignerStudio.exe [--port 5181] [file]` opens a workspace file in it. Browser keys are off, so F5, Ctrl+P
and the rest reach the workbench; links that open a window go to the default browser. Its browser profile is in
`%LOCALAPPDATA%\CodeDesignerStudio\WebView2`. While it is open it sets your Discord presence
(`desktop/src/presence.rs`, over Discord's local pipe) from what the workbench reports (`web/src/contrib/presence`).

The server listens on loopback only and refuses requests whose `Host` or browser `Origin` is not the workbench's
own (a terminal is a shell; another web page must not be able to open one).

## Checks

```powershell
cd native; cargo fmt --all --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace   # GitHub runs these too
cd web; npm run typecheck; npm test; npm run build
cd server; npm run typecheck; npm test
cd desktop; cargo fmt --check; cargo clippy --all-targets -- -D warnings; cargo test
```

## Licence

GPL-3.0 (`LICENSE.txt`). Codicons are © Microsoft, CC BY 4.0; Lucide icons are ISC.
