# Console packs

Everything Studio knows about a console comes from its pack. Studio itself has no per-console code: the
debugger, game view, Console Setup and workspaces are generic, and they read the target's `Target.Describe` over
the Console Debug Protocol. A pack adds what Describe can't: which emulators run the console and how they are
started, its game files, its firmware, and (with a script) anything extra such as views or commands.

## Where packs live

- `packs/<id>/` in this repository: shipped with Studio (PS2, N64, SNES, NES, GBA, GBC, GB, NDS, PS1, GameCube, Xbox).
  They are built into the program, which unpacks them to `%LOCALAPPDATA%\CodeDesignerStudio\packs`, and puts them right
  there when it starts: change a pack by installing your own copy. Only a compatibility list changed on the PC is kept.
  Studio run from a checkout reads the checkout's, and a `packs` folder beside the program comes before both.
- `%APPDATA%\CodeDesignerStudio\packs\<id>\`: installed by the user (Consoles view → Install from Folder…). An
  installed pack with a shipped pack's id replaces it, and uninstalling it brings the shipped one back.

Shipped packs can be disabled but not uninstalled. Disabled packs are listed in `console.disabledPacks`.

## console.json

```json
{
  "id": "n64",
  "name": "Nintendo 64",
  "version": "0.1.0",
  "publisher": "Code Designer",
  "description": "Shown in the Consoles view.",
  "console": {
    "id": "n64",
    "name": "Nintendo 64",
    "games": ["z64", "n64", "v64"],
    "firmware": [{ "name": "pif", "title": "Choose the PIF ROM", "optional": true }]
  },
  "emulators": [
    {
      "id": "px86",
      "name": "PX86",
      "programs": ["PX86.exe"],
      "args": ["-noui", "--game", "${game}", "-console", "n64", "-cdp", "0", "-cdp-port-file", "${portFile}"]
    }
  ],
  "activationEvents": ["onOpenFile:*.mpk"],
  "contributes": {
    "configuration": { "title": "Nintendo 64", "properties": { "n64.example": { "type": "boolean", "default": false, "description": "…" } } },
    "launchConfigurations": [{ "name": "PX86: N64 game", "program": "${emulator:px86}", "args": ["-noui", "--game", "${pickFile:Choose a game}", "-console", "n64", "-cdp", "0", "-cdp-port-file", "${portFile}"] }]
  }
}
```

- **`console.id`** is the id emulators describe the console with (`TargetDescription.system.id`), and gives the
  workspace extension: `.cd<id>` (`.cdn64`). With `console.fileAssociations` on, Windows opens that extension
  with Studio while the pack is enabled.
- **`console.gameList`** (a JSON file in the pack: `{"fields": ["serial", "title", "region"], "games": [[…], …]}`)
  names games by serial: the Run view's loaded game, the Game Compatibility page and the Cheat Archive use it. The
  PS2 pack builds `knowledge/games.json` from PCSX2's game index (`scripts/build-games.mjs`).
- **`console.covers`**: where box covers are, an https URL with `{serial}` in it (`SLUS-21693`, as
  `normalizeSerial` writes it). Studio's server fetches each once and keeps it (`/api/art`), so covers show offline
  after. The PS2 pack uses the community ps2-covers repository.
- **`console.gameDb`**: the console's name in PX86's game database (`PS2`, `PS1`, `GC`, `XBOX`, `N64`…). Its
  artwork, looked up by serial through the server's `/api/art/gamedb` (which asks the database's API and keeps
  what it gets), shows first; `console.covers` is used for games it has no artwork for. The game's title goes
  along, since the database knows Nintendo consoles' games by name rather than serial (a DS game's serial is its
  four-letter game code, `AMCE`). The DS pack names `NDS`, which the database does not have games for yet: its
  games show their initials until it does.
- **`console.compatibility`**: the pack's game compatibility list (a JSON file in the pack, `compatibility.json` when
  not named), kept by the Game Compatibility page: `{"emulator": "…", "games": {"<serial>": {"status": "nothing|intro|
  menus|ingame|playable|perfect", "notes", "tested": "YYYY-MM-DD", "version", "emulator", "title", "region"}}}`. An
  entry names its emulator when it is not the file's, and its title and region when the game list does not have it.
- **`console.firmware`**: what a new workspace asks for. `setting` names a setting holding the usual file (the PS2
  pack uses `ps2Emulator.bios`; the Xbox pack's flash, MCPX ROM, EEPROM and hard disk are `xboxEmulator.*` settings
  it declares itself). A workspace that names no file of its own starts with the setting's. Firmware is never downloaded or shipped.
- **`emulators`**: in order of preference. Where each one is on this machine is set once (Consoles view → Use
  Existing…) and kept in `console.emulatorPaths` (or in `pathSetting`, if given); workspaces start it as
  `${emulator:<id>}`, so a workspace can be shared between machines. `args` take the workspace placeholders:
  `${game}`, `${firmware:<name>}` (`${bios}`, `${nvram}`), `${workspaceDir}` and `${portFile}`. Start an emulator
  without its own window (PX86: `-noui`, which wants the game as `--game`): the Game editor shows the picture and sends the controls.
- **Settings:** every pack is a section of Settings under Consoles, named after it (`contributes.configuration.title`
  renames it): a path for each of its emulators that has no `pathSetting` (an entry of `console.emulatorPaths`), then
  `contributes.configuration.properties`. A setting's `example` shows in its text field while that is empty: write a generic
  one (`C:\PS2\bios\scph-70012.bin`). A feature with settings for one console puts its own section under the
  console's (`parent: "pack.<id>"`), as PS2 Online does under PlayStation 2.
- **`contributes.launchConfigurations`** are used until the user writes their own `console.launchConfigurations`.
  An emulator none of them starts needs none written: once it is on this machine, Start Emulator… lists it as
  "<emulator>: <console> game", made from its `args` (`${game}` asks for the file, firmware comes from its settings).
- **`contributes.controllers`**: pictures of the console's controllers for Console Setup, each
  `{"device", "image", "width", "height", "buttons": {"<control id>": [x %, y %]}, "sticks": [{"x", "y", "press",
  "at": [x %, y %], "radius"}]}`. `device` is the input device id the emulator describes, or `"*"` for the console's
  controller whatever its id. Control ids are the emulator's (`cross`, `l-stick-x` on the PS2;
  `up`, `cleft`, `stick-x` on PX86's N64), as Describe lists them. Controls the emulator does not describe are not shown.
  Draw the pictures yourself: never copy a manufacturer's artwork.

## The script

Only [Code Designer Studio Legacy](https://github.com/FatalityDevelopment/CodeDesignerStudioLegacy) runs
pack scripts. The app does in Rust what the shipped packs' scripts did; their sources, and the paths below, are in Legacy's
repository.

`main` is an ES module, loaded only when one of its activation events happens. Shipped packs write it in
TypeScript under `src/` (`src/main.ts`), tested with the workbench's tests, and `npm run build:packs` in `web/`
bundles it into `main.js` (React comes from `api`, never bundled; `npm run build` fails when a `main.js` is out of
date). The PS2 pack's script is the example: its memory card editor.

- `onConsole:<id>`: an emulator for the console connects (always included);
- `onWorkspace:<id>`: one of the console's workspaces is opened (always included);
- `onOpenFile:<glob>`: a file like `*.mpk` is opened;
- `onStartup`: when Studio starts.

```js
export function activate(api) {
  api.commands.register({ id: 'n64.hello', title: 'N64: Hello', run: () => api.notifications.info('Hello') });
  api.views.register({ id: 'n64.paks', containerId: 'run', name: 'Controller Paks', order: 10, render: () => api.h('div', null, '…') });
}
export function deactivate() {}
```

`api` has `pack` (`id`, `version`, `dir`, `url(file)` for its own files), `React` and `h`, `commands`, `views`,
`editors`, `statusBar`, `cheats`, `settings`, `notifications`, `input` (quick pick, input box, confirm, file dialog), `files`
(`read`, `write`, `stat`), `emulators` (`path`, `setPath`), `target` (`status`, `description`,
`call(service, method, request)` for CDP) and `subscribe`.

`api.cheats.registerFormat({id, console, name, convert | toRaw/fromRaw, detect, options, raw?})` adds a cheat code
format to Convert Cheat Codes. Formats convert straight to one another (`convert(text, toId, options)`, when the
pack converts device to device, as the PS2's does) or through the console's raw format; `options` are fields the
converter shows (hex, number, choice, checkbox). Declare them in
`contributes.cheatFormats` (`[{"id": "ps2.cb7", "name": "CodeBreaker v7+"}]`) so opening the converter loads the
pack. The PS2 pack's formats are ported from omniconvert and cb2util and tested against both (see
`packs/ps2/src/cheats/omni/fixtures/README.md`).

`contributes.fileEditors` (`[{"pattern": "*.ps2", "editor": "ps2.memoryCard"}]`) declares files the script opens
in its own editor, so opening one loads the pack first; the script registers the editor type. Console Setup's
Browse opens a slot's medium in such an editor.
Everything registered through `api` is taken back when the pack is disabled, reinstalled or uninstalled, without a
reload.

## Extension packs

A pack that is not for a console has an `extension.json` in place of the console.json, and is listed under
Extensions in the Consoles view. It turns on a feature that is compiled into Studio, and says what comes with it:

```json
{
  "id": "map-editor",
  "name": "Map Editor",
  "version": "0.1.0",
  "publisher": "Code Designer",
  "description": "Shown in the Consoles view.",
  "feature": "map-editor",
  "contributes": {
    "configuration": { "title": "Map Editor", "properties": {} },
    "fileEditors": [{ "pattern": "*.ZDB", "editor": "mapEditor.map" }]
  }
}
```

`id`, `name`, `version` and `feature` are needed. Settings and file editors are as in a console pack; the settings
have a section of their own. Installing, disabling (also in `console.disabledPacks`) and uninstalling are the same.
While the pack is disabled, the feature's commands, editor and MCP server are not there. A pack for a feature this
Studio does not have is listed with that problem.

In the code, a feature calls `packs::register_feature` when it registers itself, and asks `packs::is_feature_on`
before it does anything. An MCP server of its own is `ai_tools::register_server`, with the tools put on it by
`AiTool::on`.

## Releases: Install and Update

An emulator says where its releases are, and a pack's page then has Install, Update and Uninstall for it:

```json
{ "id": "px86", "release": { "repo": "FatalityDevelopment/PX86", "asset": "PX86-*-win-x64.zip" }, "programs": ["PX86.exe"] }
```

- **`repo`** is a public GitHub repository. Its newest release counts; a pre-release only while there is no other.
- **`asset`** is the name of the file to install, with `*` and `?`. Without one it is the Windows x64 `.zip`, or the program
  itself. The file needs the SHA-256 GitHub publishes for it, which is checked.
- The first of **`programs`** is found anywhere in the zip.

The Consoles view asks GitHub when it shows, at most once an hour (Refresh asks at once; `console.checkReleases` turns the
rest off). Installs go to `%APPDATA%\CodeDesignerStudio\emulators\<id>\<version>\`. An update takes the old version's place
once it is complete, with what the emulator saved in its own folder (PX86's `Devices`). Uninstall removes Studio's copy, never
those saves or a copy you pointed at with Set Path…. The installer never runs what it downloads.

An extension's feature is compiled into Studio, so it gets newer with Studio. A program that comes beside it (the PS2's online
servers, MapEditor.exe) is installed and updated the same way: the feature names it with `packs::register_program`.

**For a release to install,** publish a GitHub release with a Windows x64 `.zip` that has the program in it
(for Ps2Emulator: `ps2-windows-x64.zip` with `ps2.exe` inside).

The `catalog/` folder is only read by Code Designer Studio Legacy.
