<p align="center">
  <img src="docs/images/welcome.webp" alt="Code Designer Studio's welcome page" width="900">
</p>

<h1 align="center">Code Designer Studio</h1>

<p align="center">
  Play retro console games, step through their code, and build your own.<br>
  One Windows app that looks and works like VS Code, with the emulator, the debugger and Claude inside it,<br>
  and MCP tools that let your AI work the whole thing.
</p>

<p align="center">
  <a href="#your-ai-has-the-debugger-mcp">AI and MCP</a> ·
  <a href="#see-it-work">See it work</a> ·
  <a href="#consoles">Consoles</a> ·
  <a href="#get-started">Download</a> ·
  <a href="docs/features.md">Every feature</a> ·
  <a href="native/README.md">The app in detail</a>
</p>

![The game running beside its memory, with the bytes that just changed in orange](docs/images/memory.webp)

*SOCOM II running on the left, its memory on the right. The orange bytes changed in the last moment.*

## Your AI has the debugger: MCP

Most assistants can only talk about a game. In Code Designer Studio, yours can play it, stop it, read it and change it.
Studio is built around the [Model Context Protocol](https://modelcontextprotocol.io): more than 100 tools connect Claude,
ChatGPT or Gemini to the running game and to the workbench you are looking at. Every chat has them, with your own sign-in;
the debugger's join in once you have chosen your emulator.

![Claude reading the ammo count and squad from the running game](docs/images/chat.webp)

Ask in plain words:

- *"Find where my ammo is kept and make a cheat that freezes it."*
- *"Break when my health changes and explain the code that did it."*
- *"What changed in memory between these two snapshots?"*
- *"Name the functions in this part of the code and save the labels."*

| MCP server | What your AI can do with it |
|---|---|
| **Studio**, about 60 tools | See and use the window, search and write cheats, name addresses, read code with your labels, test code, find structs, build mod menus, and keep notes on each game for the next chat |
| **The emulator's debugger**, 40 to 60 tools per emulator (PS2, DS and Xbox) | Pause, step, set breakpoints and watchpoints, read and write memory and registers, scan for values, trace, take screenshots, press buttons |
| **Map Editor**, more than 30 tools | Open a map, look at it from anywhere, move and place things, edit models and textures, and save, with the same undo as you |
| **Your own** | Add any MCP server, by command or URL, on the MCP Servers page |

**You stay in charge.** Tools that only look run by themselves. Before one writes to the game or changes a file, the chat
asks you, unless you allowed it always. Studio saves the files and the game's state first, so you can go back. Its tools
listen on your PC only.

**They work without Studio too.** Any MCP client can debug a game with the emulators or edit maps with
[MapEditor](https://github.com/FatalityDevelopment/MapEditor). For Claude Code:

```powershell
claude mcp add ps2 -- C:\path\to\ps2.exe mcp --attach 127.0.0.1:28100   # a game started with --debug-server 28100
claude mcp add map-editor -- C:\path\to\MapEditor.exe mcp
```

## See it work

### Find a value and freeze it

The Cheat Scanner searches the game's memory for a number you can see, such as your ammo. Fire a shot, scan again, and
keep going until a few addresses are left. Then name the right one, change it, or freeze it.

![The Cheat Scanner with its results and a saved address](docs/images/scanner.webp)

### Stop the game and read its code

Pause anywhere, or set a breakpoint and let the game run into it. Step through each instruction with the registers, call
stack and threads beside it, and notes on what each line does.

![A breakpoint hit in the Disassembly](docs/images/breakpoint.webp)

### See what changed

Take a snapshot, do something in the game, and compare. Red is before, green is now, and any change copies out as a
cheat code.

![Memory Diff between a snapshot and memory now](docs/images/memory-diff.webp)

### Write a cheat and watch it run

Code Designer Script is checked as you type. Apply it, and the running game changes at once. The Hook Wizard writes the
harder kind for you: it makes the game jump to your code and back.

![A script on the left, applied to the game on the right](docs/images/script.webp)

### Edit the maps

The Map Editor opens SOCOM's maps in 3D. Move, turn, copy and place things, or open one in the Model Editor to change its
shape and textures.

![An oil rig's control room in the Map Editor, with a chair selected](docs/images/map-editor.webp)

![A crane in the Model Editor, with its texture underneath](docs/images/model-editor.webp)

### Play online again

PS2 Online runs private servers for games whose official ones are gone. The page shows who is on and what each server is
doing, and the Packet Viewer decodes what the game and the servers say to each other.

![SOCOM II logged in to a private server, with the Online Servers page](docs/images/online-servers.webp)

![The Packet Viewer decoding the game's traffic](docs/images/packets.webp)

## More tools

| | |
|---|---|
| [![Cheat Manager](docs/images/cheat-manager.webp)](docs/images/cheat-manager.webp)<br>**Cheat Manager:** a game's cheats in lists. Tick them and send. | [![Cheat Archive](docs/images/cheat-archive.webp)](docs/images/cheat-archive.webp)<br>**Cheat Archive:** search folders of old cheat files by game. |
| [![Struct Finder](docs/images/struct-finder.webp)](docs/images/struct-finder.webp)<br>**Struct Finder:** works out an object's fields from how the game uses it. | [![Code Coverage](docs/images/code-coverage.webp)](docs/images/code-coverage.webp)<br>**Code Coverage:** which functions ran, and which are new since a mark. |
| [![Access Trace](docs/images/access-trace.webp)](docs/images/access-trace.webp)<br>**Access Trace:** every instruction that read or wrote an address. | [![Hook Wizard](docs/images/hook-wizard.webp)](docs/images/hook-wizard.webp)<br>**Hook Wizard:** makes the game run your code. |
| [![Code Test Run](docs/images/code-test-run.webp)](docs/images/code-test-run.webp)<br>**Code Test Run:** runs your assembly once, checks it, puts everything back. | [![Label Manager](docs/images/labels.webp)](docs/images/labels.webp)<br>**Label Manager:** names for addresses, shown in the code. |
| [![Memory card](docs/images/memory-card.webp)](docs/images/memory-card.webp)<br>**Memory cards:** the saves with their 3D icons, to import and export. | [![Controller](docs/images/controller.webp)](docs/images/controller.webp)<br>**Controller:** click to press, or build a button code for a cheat. |
| [![Code Converter](docs/images/code-converter.webp)](docs/images/code-converter.webp)<br>**Code Converter:** between CodeBreaker, Action Replay, GameShark and raw. | [![Mod-Menu Builder](docs/images/mod-menu.webp)](docs/images/mod-menu.webp)<br>**Mod-Menu Builder:** turns cheats on and off from the controller. |
| [![Console Setup](docs/images/console-setup.webp)](docs/images/console-setup.webp)<br>**Console Setup:** controllers, memory cards, disks and accessories. | [![Workbench](docs/images/workbench.webp)](docs/images/workbench.webp)<br>**The workbench:** files, search, split editors and terminals, with VS Code's keys. |

There is more: save states, a code porter, function signatures, a hard disk browser, game compatibility lists, Discord
presence and others. [docs/features.md](docs/features.md) lists everything.

## Consoles

Each console is a pack in [`packs/`](packs), and Studio drives every emulator through the same debug protocol.

| Emulator | Consoles |
|---|---|
| Ps2Emulator | PlayStation 2 |
| NdsEmulator | Nintendo DS |
| XboxEmulator | Xbox |
| PX86 | Dreamcast, Game Boy, Game Boy Color, Game Boy Advance, GameCube, Genesis / Mega Drive, Nintendo 64, NES, PlayStation, Saturn, Super Nintendo |

PlayStation 2 has the most tools, and the pictures on this page are all from it. The Map Editor and PS2 Online are
extension packs, each with a repository of its own. [docs/console-packs.md](docs/console-packs.md) explains how to add a
console.

## Get started

Download **CodeDesignerStudio.exe** from the [releases](https://github.com/FatalityDevelopment/CodeDesignerStudio/releases)
and start it: it is the whole program, with nothing to install, for 64-bit Windows. It is not signed, so Windows may ask
first (**More info**, then **Run anyway**). Each release has its source code beside it.

1. Get an emulator, as Studio comes with none: in **Consoles**, choose your console and press **Install** beside
   [PX86](https://github.com/FatalityDevelopment/PX86/releases), which runs every console above. For a copy you already have,
   press **Set Path…**.
2. Press **Start…** beside it and pick your game, or choose **New Console Workspace…** on the welcome page to keep the game
   with its settings. Studio comes with no games and no BIOS.
3. Press **F5** to play. **F6** pauses, **F10** and **F11** step, and **Ctrl+Shift+P** finds every command.

## For developers

To build it you need [Rust](https://rustup.rs) and git. Cargo fetches the two programs that are built in,
[MapEditor](https://github.com/FatalityDevelopment/MapEditor) and [PS2Online](https://github.com/FatalityDevelopment/PS2Online).

```powershell
cd native
cargo build --release
```

The program is `target\release\CodeDesignerStudioNative.exe`. The build is large: set `CARGO_TARGET_DIR` to put it on
another drive.

```
native/   Rust + GPUI: CodeDesignerStudioNative.exe, the app. New work goes here
packs/    Console packs and extension packs
catalog/  Where each emulator is released, for Install and Update
docs/     The feature list, the console pack format, the plans and this page's pictures
proto/    The debug protocol the app and the emulators speak
```

The TypeScript build before this app is [Code Designer Studio Legacy](https://github.com/FatalityDevelopment/CodeDesignerStudioLegacy).

In the app, the workbench owns no feature. Each one lives in `native/src/contrib/` and plugs into the registries in
`native/src/platform/`: commands, keybindings, views, editors and settings. [native/README.md](native/README.md) has the
details.

Run the checks before a commit; GitHub runs them too:

```powershell
cd native; cargo fmt --all --check; cargo clippy --workspace --all-targets -- -D warnings; cargo test --workspace
```

To release a version, publish a release on GitHub: [native/README.md](native/README.md#releases).

## Licence

GPL-3.0 (`LICENSE.txt`). Codicons are © Microsoft, CC BY 4.0; Lucide icons are ISC. The games shown belong to their owners.
