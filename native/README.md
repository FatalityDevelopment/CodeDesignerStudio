# Code Designer Studio, native

The workbench drawn natively with [GPUI](https://gpui.rs) (Zed's UI framework) and
[gpui-component](https://github.com/longbridge/gpui-kit): one process, no browser window, no Node server.
It looks like the web build before it ([Code Designer Studio Legacy](https://github.com/FatalityDevelopment/CodeDesignerStudioLegacy),
where the `web/` and `server/` paths named here and in the code's comments are): the same
`--vscode-*` colours (`src/theme.rs`), sizes, codicons and VS Code command ids and keys.

## Layout

The same split as `web/src`:

- `src/base`: no workbench knowledge (icons, per-user UI storage in `%APPDATA%\CodeDesignerStudio\native-state.json`).
- `src/platform`: the registries: commands, keybindings, menus, view containers and views, editor types,
  status bar items, output channels.
- `src/workbench`: renders what is registered (title bar and menus, activity bar, side bar, editor tabs,
  panel, status bar, quick input). It owns no feature.
- `src/contrib`: every feature, each registering itself in `contrib/mod.rs` and using only `platform`
  (and the workbench's editor service).
- The Map Editor is a program and repository of its own (FatalityDevelopment/MapEditor). Its library is built
  in here, and `contrib/map_editor.rs` puts it in Studio's window. See [The Map Editor](#the-map-editor).
- The PS2's online servers are PS2Online, the same way (FatalityDevelopment/PS2Online; `contrib/online/service.rs`).
  See [The online servers](#the-online-servers).

## What works

- Menus (File, Edit, Selection, View, Go, Terminal, Help) with keybindings and check marks, the command
  palette (F1, Ctrl+Shift+P) over the command center, and Quick Open (Ctrl+P).
- Open File / Open Folder (Windows' own dialogs), the Explorer tree, Open Editors, New File / New Folder.
- A code editor per file (Tree-sitter highlighting, find, undo), preview tabs, dirty dots, Save / Save As /
  Save All / Revert, asking before closing unsaved changes; binary files in a hex view.
- Editor groups: Split Editor (Ctrl+\), Ctrl+1/2/3, Close All Editors in Group.
- Settings (Ctrl+,) and Keyboard Shortcuts (Ctrl+K Ctrl+S) editors. Settings live in the same
  `%APPDATA%\CodeDesignerStudio\settings.json` as the web build's, edited in place so comments survive.
  An empty text field shows an example of what goes in it.
- Consoles: each pack's page shows the newest release of its emulators (Ps2Emulator and PX86, say) and of an extension's
  program, with Install, Update and Uninstall (`contrib/releases.rs`, `docs/console-packs.md`).
- Keyboard Shortcuts: double-click a command and press its new keys, or right-click to add, remove or reset. They are
  kept in `keybindings.json` beside settings.json, in VS Code's form (`-command` takes a default away; `when` is kept
  but not used).
- Find in Files (Ctrl+Shift+F): text, whole words or a regular expression over the open folder, leaving out what
  `.gitignore` and `files.exclude` name; a click opens the place.
- Reopen Closed Editor (Ctrl+Shift+T), and an Explorer that shows files made or removed outside Studio.
- Output panel with channels; integrated terminals (ConPTY through `alacritty_terminal`) with PowerShell,
  Command Prompt or Git Bash: select with the mouse (double-click a word, triple-click a line), Ctrl+C copies a
  selection and interrupts without one, right-click copies or pastes.
- Layout toggles (Ctrl+B, Ctrl+J, maximise panel, status bar), resizable side bar and panel, all remembered.

- Run and Debug for Ps2Emulator over the Console Debug Protocol (gRPC, generated from `proto` with
  protox): Start Emulator… from a launch configuration (yours, else the PS2 pack's), Attach…, Stop; Pause,
  Continue, Step Over / Into / Out (F5, F6, F10, F11, Shift+F11); where the CPU stopped; every CPU's registers;
  breakpoints (add, enable, remove, stop only at the nth hit, a condition where the emulator takes one, or log instead
  of stopping), kept per game and set again when it next runs; the emulator's output in the Emulator channel. The Emulator view shows the
  loaded game (its box cover, title and region from the pack's game list, serial, hash), the memory regions as
  buttons (code opens in Disassembly, data in Memory), the CPUs with where each is paused, and the devices, both open
  at first (the panes below start closed). Its run controls show while the debug toolbar is hidden. Registers show short (the whole value in a hover
  hint) with what the last step changed in orange; CPUs, groups and panes stay folded or open as they were left.
- Covers: your artwork folders first (`console.artworkFolders`), then PX86's game database, then the pack's cover
  source (the ps2-covers repository), fetched off the UI thread over Windows' own TLS and kept in the web build's
  cache (`%APPDATA%\CodeDesignerStudio\art`), so covers either build has seen show offline.
- Memory Map: each memory space, its regions and their I/O registers as a tree; a click shows the place in Memory.
  Modules: the loaded modules (Modules.List, read again as modules load); a click shows a module's code.
- Disassembly: a CPU's code with the PC and breakpoints in the margin, operands coloured by register role, the
  emulator's hints; Go to, Back and Forward (Alt+Left, Alt+Right), Follow PC, F9 toggles a breakpoint, Ctrl+F10 runs to the line, a branch
  target goes there. The memory strip, the registers and the debug tools (call stack, threads, breakpoints, watches,
  modules) show and hide from the toolbar and resize by their sashes, all remembered; it comes forward when a breakpoint stops the emulator (`debug.focusEditorOnBreak`).
- Hook Wizard (Disassembly's Hook Here, or Cheats: Hook Wizard): makes the game run your assembly. The instruction
  decides the hook: a `jal` goes to your code and then on to its function, a `jr ra` returns through it, and two
  ordinary instructions move into your code, which jumps back past them. Find Free Space lists runs of zeros in EE
  RAM; Watch It traces the place for 10 seconds of play to show whether anything reads or writes it. The wizard
  writes the script (your code saved between the registers it uses and restored, the moved instructions, the way
  back), compiles it with the emulator's compiler as you type, and adds it to the cheat list or applies it now.
- Live Patch (CDS: Toggle Live Patch on Save, or `cds.livePatchOnSave`): while it is on (the status bar says so),
  saving a `.cds` file applies it to the running game as CDS: Apply does, its asserts checked first.
- Cheat Manager: cheats are grouped by section, in the order of the list's file. Groups fold, their tick is for all of
  their cheats, and cheats and groups are dragged to another place. The toolbar and a mark on each cheat say whether
  the emulator holds them now or the list changed since it was sent.
- Cheat Scanner: says what to do next at each step, with Saved Addresses beside the results (below them when narrow).
- Tools (View › Tools, Run › All Tools): every tool by what it is for, with a filter; those that need an emulator say
  so while none is connected. A page added to View › Emulator is listed by itself; its line is in `tools_page.rs`.
- Check Conflicts in the Cheat Manager: compiles each ticked cheat and says which of them write the same memory
  (the 0/1/2 writes, increments, serial writes, copies and bit operations; pointer writes are counted apart).
- Code Test Run (Cheats: Code Test Run): runs a piece of assembly on the game once. The registers and words you
  set are set, the EE runs from the code's first instruction to its end (or a `jr ra`), and what you expect
  (`v0 == 42`, `[000A0000] != 0`) is checked against what it left, with the registers it changed; then the memory
  and registers are put back and the game goes on. Code that never ends is stopped after 2 seconds.
- Struct Finder (Cheats: Struct Finder): traces every access to an object while the game plays and lists the
  fields its code touched: offset, size, a type guess (float when the FPU loads it, pointer, flag), reads and
  writes, the values seen and the instructions (a click opens Disassembly); Copy as C Struct.
- Function Signatures (Cheats: Function Signatures): makes a set of signatures from a game's named functions
  (jump targets, `lui` halves with their offsets and `gp` offsets masked), kept in Studio's `signatures` folder,
  and finds them in another game; Add Labels names each one found in exactly one place.
- Code Hunter (Cheats: Code Hunter): say what to find (health, ammo, money…) and what you know about it; Start
  Hunting opens a chat where Claude scans, narrows and proves the address with the emulator's debugger tools, then
  answers with the cheat's codes.
- Mod-Menu Builder (Cheats: Mod-Menu Builder): puts ticked cheats on controller buttons in one cheat of plain raw
  codes: the modifier (L1 + R1) with a cheat's button turns it on, with Select added turns it off; each cheat has a
  flag in free memory and its codes run only while it is set. The pad word comes from the Controller's Joker panel.
- Memory: any memory space as hex and text, paged by wheel, keys and Go to, with Back and Forward (Alt+Left, Alt+Right); typed hex writes bytes; changed
  bytes highlighted; Live refreshes while running. The region under the cursor, its value as u8/u16/u32, the
  device register there with its fields decoded, and a right-click menu (Copy Address, Show in Disassembly,
  Break on Write / Read). Select with Shift or the mouse; copy, paste and fill bytes (Ctrl+C, Ctrl+V, Fill…), undo
  and redo writes (Ctrl+Z, Ctrl+Y), and find bytes (`12 ?? 34`) or text (Ctrl+F, F3).
- Saved Addresses in the Cheat Scanner: addresses kept per game with a name, their value live, changed or frozen. The list
  is copied as text and added to another's.
- Labels: the emulator's symbols and your label sets name addresses in Disassembly (higher layers win: yours
  over the game's over the OS's; each processor of every console has its own), branch targets and hint addresses by name, a function's signature beside it;
  N (or right-click) adds or renames your label. The Label Manager (the Labels tool) lists the game's sets as
  Code Designer keeps them (members under their pointers and structs, live values, Live to poll), with the form
  to add and edit labels, New Set, Rename, Delete, and Import / Export of Code Designer's label-set JSON. With no
  console workspace yet, sets are kept in the state file.
- Console Setup (Run > Console Setup, or the Game view's gear): Controllers (a port's device, the controller's
  picture from the pack, each control's key and gamepad input bound by clicking then pressing, with a live test;
  kept in `console.controllers`, which the Game view plays with), Memory Cards & Storage (New, Insert, Eject and
  Save Now per slot, card files and folder cards) and Accessories (each expansion slot's option).
- The PS2 Memory Card Browser and HDD Browser (Run menu, Browse on a slot in Console Setup, or by opening a `.ps2`
  card, a folder card or an `*hdd*.raw` image, as the pack's `fileEditors` say). A card's saves with their 3D icons,
  Export as .psu, Import (.psu, .max, .cbs, .sps, .xps, .psv, folders, drag and drop), Delete, Format; a change keeps
  a copy of the card beside it, and is refused while the card is in a running emulator. A disk's partitions and
  their PFS files with Export, read only. Reopen Editor With Text Editor shows such a file's bytes.
- Chat: Claude, ChatGPT or Gemini in the secondary side bar (Ctrl+Alt+I; Ctrl+Alt+B shows the bar). Claude runs the Claude Code CLI
  directly in stream-json mode with your own sign-in, in the open folder. Replies stream in as Markdown; tool
  calls are cards with their input (edits as a diff) and result; approvals are answered in the chat (Allow,
  Always Allow, Deny), with cards for Claude's questions and plans; a turn ends with its time, tokens and cost.
  Model, effort and permission mode pickers; messages sent while Claude works wait in a queue; Stop interrupts.
  The model menu lists what the installed program (Claude Code, Codex or Gemini CLI) offers the account. An older one does
  not know the newest models, so the menu (and Accounts) offers its update when there is one; the list is read again once
  it is in.
  Chats are saved where the web build saves them and continue with --resume (Show Chats..., New Chat), in the folder
  they began in with the open one beside it (--add-dir). A chat is saved as Claude works, so one cut off (Studio
  closed or crashed) offers Continue; when Claude Code no longer has the conversation, or another account is chosen,
  Claude is given the saved chat as text. A chat left while Claude works goes on in the background and says when it is
  done or needs an answer. Continue a Claude Code Session... opens one begun in a terminal.
  Code is coloured as the Disassembly colours it, in replies (fences cds, mips, arm, x86, listing, hexdump, codes,
  registers), tool results, approvals and diffs. A code block has Copy, and for the game's code Disassembly, Open as
  Script, Apply and Stop; addresses in replies open the Disassembly, file links the editor. What Studio's tools did
  shows as cards (chat.view.cards): listings, memory, cheats and labels.
  Every chat gets Code Designer's own MCP server, studio, built into this executable (`--mcp-studio`, which
  Claude Code starts; it reaches the app over loopback with a per-run token): ui_state, ui_screenshot (the window
  as a picture), ui_click (with Shift, Ctrl or Alt) / ui_type / ui_key / ui_scroll at the screenshot's positions, ui_commands and
  ui_run_command, ui_open (files, Disassembly or Memory at an address), ui_close, ui_wait, ui_hover, ui_drag, ui_window,
  ui_read_output, ui_dialog_answer (Windows' own file and question dialogs, answered ahead), and device_list /
  device_storage / device_expansion. What Claude does is written to the Output's Claude channel.
  `STUDIO_TOOLS_INFO=<file>` writes the port and token there, for trying the tools without Claude Code.
  Features add tools of their own to it (`platform/ai_tools.rs`), working on every console through the debug
  protocol, as the old Code Designer bridge's did: studio_status (start here), label_* (search, read and name
  addresses and struct fields in the game's label sets), cheat_* (the cheat lists a section at a time, search, add,
  edit, compile, convert between the console's formats, apply through the cheat engine or once, stop), code_*
  (listings with Studio's labels, code as a CDS script, callers, call graph, strings, a value across snapshots),
  data_format_* (stretches Disassembly shows as words, floats or text), progress_* (Markdown notes per game in
  `%APPDATA%\CodeDesignerStudio\progress`, for the next chat) and tool_* (test run, free space, mod menu,
  conflicts, cheat porter, function signatures, Struct Finder). Tools that only look run without asking.
  Each message carries what Studio has now (the game, where it is paused and in which function, the editor in
  front with its selection), behind chat.studioContext. A PreToolUse hook saves each file before Claude edits it
  and the game's state before Claude first changes the game in a turn: the turn's card has Keep and Undo per file
  and Load It for the state, and a message can restore the files to before it. Messages have Copy and Edit; Retry
  sends the last one again; / suggests Claude Code's skills and /compact, @ suggests labels, cheats and files
  (Enter puts in the first); Up in an empty input brings back the last message; Ctrl+F finds in the chat; Compact
  frees the context; addresses in tool results open Disassembly; a turn that ends while Studio is in the background
  flashes its taskbar button. Ask Claude is in the Cheat Manager, in Terminal (Ask Claude About Terminal Output) and in
  the Disassembly's and Memory's context menus: explain the function or the instruction, what the bytes are or how
  they are laid out, or a question you type, sent with the code or the selected bytes as they are now (`console/ask.rs`).
- Edit on a message asks it differently in a branch: a chat of its own with what came before, going on in a copy of
  Claude Code's conversation (`--fork-session`, from the message before it; `resume::branch_point`), or told what was
  said when there is none. The first chat stays, and files and the game are not put back.
- An approval offers Always in This Project too: a command exactly as it was, a site, a tool, or edits of files inside
  the folder (not its `.git`, `.claude`, `.codex`, `.gemini`, `.mcp.json`, `CLAUDE.md` and the like). It is kept with the user's state, never in the
  folder, which could else allow itself things (`chat/allowed.rs`). Chat > Always Allowed in This Project... takes
  them back.
- Cards for the game: a **patch** shows what a write to memory changed, before and after, as instructions where it is
  code, with Undo and Apply Again; it asks first when something else wrote there since (`console/patches.rs`;
  Studio's `memory_patch`, and Ps2Emulator's `write_memory` read around). A **call graph** opens and folds, reads
  deeper when asked and lists callers (`chat/graph_card.rs`). A **struct** (`struct_show`, `tool_struct_find`) shows
  its fields' values as the game runs, read only while it is on screen (`console/live_struct.rs`).
- When the game stops at a breakpoint, watchpoint or exception, a card over the chat's input shows why, the code
  there, the registers that code uses (changed ones marked) and who called it, with Ask Why, Ask… (your own
  question), Continue and the steps. It follows steps, goes when the game runs, folds and closes, and
  `chat.view.stops` turns it off (`chat/stop_card.rs`, read by `console/stopped.rs`). Run > Ask Claude Why the Game
  Stopped asks the same after any pause.
- ChatGPT and Gemini in the chat (the first picker under the input, or `chat.engine`): each is its own program with its
  own sign-in, spoken to over stdio and translated to and from Claude Code's messages (`chat/engine.rs`), so approvals,
  diffs, Undo, Studio's tools and saved chats are the same.
  - ChatGPT is OpenAI's Codex CLI (`codex app-server`, `chat/codex.rs`; `npm install -g @openai/codex`), with a ChatGPT
    plan or an OpenAI API key, which Codex keeps. Ask and Edit automatically ask as with Claude; Auto works in Codex's
    sandbox (the open folder, no network) and asks to go beyond it; Plan lets it only read.
  - Gemini is Gemini CLI (`gemini --acp`, `chat/gemini.rs`; `npm install -g @google/gemini-cli`), with a Gemini API key
    from Accounts or Gemini CLI's own sign-in. Its mode that asks about nothing (`yolo`) is never used. It starts no MCP
    servers in a folder it does not trust: Chat > Trust This Folder for Gemini... asks first, since that also makes it
    follow the folder's own `.gemini` settings. Google moved its AI plans from Gemini CLI to Antigravity, which is not
    supported here.
  - Choosing another engine goes on in a new conversation with the messages so far as text. What fills the context by
    kind, agents, hooks and Agents & Skills are Claude Code's only; servers set up in Codex or Gemini CLI themselves are
    switched off there, not by the chat's In chat switch.
- Accounts (the account button, or the chat's title bar): Claude Code's install and each account's sign-in, Sign In
  (Claude Code's sign-in in its own window) and Sign Out, added Claude accounts (each in a configuration folder of
  its own), which one the chat uses (chat.claude.account), and an Anthropic API key, shown masked; Codex's ChatGPT sign-in, and a
  Gemini API key.
  Kept in the same files as the web build's (a GitHub token saved there is shown to be removed: Studio does not use it).
- MCP Servers: Code Designer's own servers (studio, those of features such as the Map Editor, and the emulator's debugger once its path is set), then Claude
  Code's (User, and the open folder's), each checked by connecting to it, with its tools, an In chat switch, and a
  form to add a local command or a URL (through `claude mcp add-json`) or remove one.
- Map Editor (File > Open Map…, or a .ZDB or .CDB from the Explorer): SOCOM II's maps in 3D, the feature of the Map
  Editor extension pack. What the map places, its models and its problems are listed on the left; what is selected is
  moved, turned and scaled with its handles or by numbers, copied, deleted, and any of the package's props is placed
  with a click. Undo and redo, Save (the original stays once as .bak), Save to a Copy, and Save as Memory Card Pack.
  Its MCP server, map-editor, is listed on MCP Servers and in every chat while the pack is enabled: Claude opens a
  map, reads what it places, edits it, looks at it from anywhere (assets_view) and saves it, on the same map and with
  the same undo as the page. It also opens the maps and models of SOCOM, SOCOM 3, Combined Assault, the Fireteam
  Bravos, Star Wars: Battlefront and Grand Theft Auto: San Andreas, with fewer edits, and exports their models to
  SOCOM II. Save to a New Disc Image writes a copy of the game's disc with the edits, and Play in the Emulator starts
  one. Unsaved edits are kept every few minutes (Map Editor: Autosave Minutes) and offered again after a crash.
  Shift and drag (or Shift+click) works on several things at once: moved, turned, scaled, lined up, stood on the
  ground, hidden, copied to another map or kept as a prefab. Drags keep to a grid, the ground or corners as the Snap
  menu says. A model is placed with a click (P) or painted with a brush (B). The panels on the right have what is
  selected, the map's actions, its mission (objectives, actors, weapons, texts) and every edit made; the View menu
  has the layers, what is solid among them, shading, light, a dark
  or blueprint background, bookmarks and walking. M measures, N is the minimap.
  Double-click a prop, or Map Editor: Open Models…, for the Model Editor: the package's models, their parts and
  textures. 1 to 5 choose what a click takes (the model, a drawing, a batch, vertices, faces); it is moved, turned and
  scaled as on the map, extruded, inset (I), copied, mirrored and added to with shapes or an OBJ. The UV editor is under
  it. P paints the model's colours, T its texture; textures are replaced, added, imported and exported as PNG, and
  palettes changed colour by colour. Models come from other packages and go out as OBJ. Undo and Save are the map's.
- Online Servers (Run > Online Servers): the PS2's private online servers, the feature of the PS2 Online extension pack.
  Start and stop them, see each one's state and traffic and who is online; Log shows theirs in the PS2 Online output
  channel. A launch with `${onlineServer:ps2.ps2online:...}` starts them first. The Packet Viewer reads their traffic.
- Controller (Run > Controller, or the Emulator view's controller button): the pack's controller picture, live.
  Click to press a button (Shift-click holds it), drag the sticks, and the keys bound in Console Setup work while it
  has the focus; what is sent lights up, and what the game reads is outlined once its pad word is known. The Joker
  builder beside it: a combination (clicked in Build Joker, or Capture), the pad word found live (Snapshots before
  and while the combination is held), and the activator code around the codes to gate, to copy. Its input is sent
  together with the Game view's (keyboard and gamepads), its own controls winning.
- Game: the emulator's screens streamed (Media.Frames), opened when an emulator connects; played with the
  keyboard (port 1, while the picture has focus) and gamepads through gilrs (pad n plays port n), with the
  bindings Console Setup saves in `console.controllers`, else the web build's defaults; Pause and Advance one
  frame.
- Full screen (Alt+Enter, a double click on the picture, or the Game view's button; Escape or Alt+Enter leaves): the
  game alone at its own aspect, keyboard and gamepads still playing. Any editor's view can fill the screen this way
  (`workbench/full_screen.rs`); another editor coming forward (a breakpoint) ends it.
- Quick Save (F7) and Quick Load (F8): nine slots per game, one current (Shift+F7 chooses; the Game view's Save States
  button shows them with pictures and times). A save is a new file until it is whole, and a load keeps the state from
  just before it, which Undo Load (Shift+F8) brings back. Kept in `%APPDATA%\CodeDesignerStudio\states\slots`.
- Save Screenshot (the Game view's camera): the console's screen as a PNG at its own size, in
  `console.screenshotFolder`, else `Pictures\Code Designer Studio`.
- Recent games (Run > Start Recent Game…) and folders (File > Open Recent…), newest first; the Welcome page shows them
  with the games' covers. A game starts the way it did last; one whose file is gone is shown as missing.
- Game sound (`media.audio`; the DS and PS2 emulators stream it): played through Windows' default output (`waveOut`) while the
  game runs, with Mute and the volume in the Game view's bar. Muted until you unmute it, which is remembered.
- Code Coverage (View > Emulator; needs `trace.execution`, which the DS, Xbox and PS2 emulators have): Record lists every
  function that ran, by your labels, or a range where there is none, with how often; Mark a moment and New Since Mark is
  what had not run before it ("what runs when I press jump"). Sorts by any column; a click opens Disassembly; Copy gives
  tab-separated text. `console.markCoverage` can be given a key, for marking while playing.
- Change Game (Run menu): another game file in the running emulator, whose breakpoints, labels, saved addresses and
  cheats follow; Take the Game Out empties it. The DS emulator can; the PS2's and the Xbox's take their game when they
  start, and Studio says so.
- The Packet Viewer opens and saves `.pcapng` (each packet's direction kept in its flags, the whole Ethernet frame) as
  well as `.pcap`.
- The debug toolbar (`debug.toolBarLocation`): docked in a row of its own above the editors while an emulator runs,
  floating over them, or hidden.
- Notifications: errors, and what can be undone (a deleted cheat), show for a moment in the bottom right corner, and
  the status bar's bell opens the list. A line logged as `[error] ...` becomes one by itself; features add others
  through `platform/notifications.rs`.
- Files Studio cannot read (a console's compatibility list, the Debug Commands, accounts.json) are left as they are:
  it says so, and changes nothing until they are repaired.

- Every console with a CDS dialect (the PS2's MIPS, the DS's ARM/Thumb, the Xbox's x86) is handled alike
  (`console/consoles.rs`): a script's dialect comes from its own lines (`thumb`, `cpu arm7`; `eax`, `ptr`; `$v0`),
  else the connected console. Its words are coloured, it is compiled by that console's pack emulator (`<emulator>
  cds compile - --json`) and applied in its format to its CPU (ps2-raw on the EE, nds-ar on the ARM9, xbox-raw on
  the x86); the Cheat Scanner and Memory Diff copy codes in the console's format; Access Trace traces the CPUs'
  buses the emulator describes. Controller pictures may be SVG (the DS pack's), drawn with resvg.
  Controls bind by default on every pad (the Xbox's triggers, White/Black, Back and sticks included); the DS's
  touch screen is the mouse on it in the Game view; Joker codes are built for the DS too (Action Replay tests on
  KEYINPUT and the X/Y copy at 027FFFA8), each console keeping its own combination.

Live members in the listing, data formats, disassembly search, file checkpoints and attachments, packs' scripts
and the rest of `web/src/contrib` have not moved over yet.

For trying commands at startup (development): `STUDIO_RUN_COMMAND=<id>[;<id>...]`, with `STUDIO_RUN_ARG` for
the first one's argument (a path for `workbench.action.files.openPath`, an address for `console.attach`), `id=argument` for any
one's, and `STUDIO_RUN_DELAY_MS` between them.

## The Map Editor

The editor's code is only in the MapEditor repository, where it is also a program that runs without Studio. Prefabs,
character presets and recent files (`%APPDATA%\MapEditor`) are the same in both; the settings here are Studio's.

`Cargo.toml` names the commit of MapEditor that is built in. To take a newer one, put its hash in `rev` and run
`cargo update -p map-editor-app`. To try changes that are not pushed yet:

```powershell
cargo build --config 'patch."https://github.com/FatalityDevelopment/MapEditor".map-editor-app.path="C:/path/to/MapEditor"'
```

Cargo fetches it with git's own sign-in (`.cargo/config.toml`). GitHub's check reads it with the repository secret
`MAP_EDITOR_TOKEN`: a token that can read the contents of FatalityDevelopment/MapEditor and FatalityDevelopment/PS2Online.

## The online servers

The servers, and the page that shows them, are only in the PS2Online repository, where they are also a program with a
window that runs without Studio. Accounts are the same in both (`ps2Online.dataDirectory`); the settings here are Studio's.
Studio starts `ps2-online.exe` from PS2Online: Server Path, else from beside Ps2Emulator. Only one copy of the servers runs
on a PC at a time.

A newer PS2Online is taken as a newer MapEditor is (`ps2-online-app`). `packs/ps2-online/extension.json` is a copy of its
`crates/app/extension.json`, with the servers' settings: copy it too (a test compares them).

## Checks

```powershell
cargo fmt --all --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace
```

GitHub runs them on every pull request that touches this folder (`.github/workflows/native.yml`).

## Releases

Publish a release on GitHub, with a new tag on `main`. `.github/workflows/release.yml` builds the program from that tag and
attaches it as `CodeDesignerStudio.exe` in about an hour; GitHub adds the source code itself. To attach it to a release
that has none, run the workflow by hand (Actions > Release > Run workflow) with the release's tag.

The exe is all there is: the C runtime is linked in, and so are the packs (`contrib/shipped_packs.rs`).

## Build

GPUI needs Rust 1.100 (`rust-toolchain.toml` pins it for this folder). The build output is large; on this
machine it goes to F:

```powershell
$env:CARGO_TARGET_DIR = 'F:\studio-native-target'; cargo build --release
```

The program is `F:\studio-native-target\release\CodeDesignerStudioNative.exe`.
