# Console packs

Everything Studio knows about a console comes from its pack. Studio itself has no per-console code: the
debugger, game view, Console Setup and workspaces are generic, and they read the target's `Target.Describe` over
the Console Debug Protocol. A pack adds what Describe can't: which emulators run the console and how they are
started, its game files, its firmware, and (with a script) anything extra such as views or commands.

## Where packs live

- `packs/<id>/` in this repository: shipped with Studio (PS2, N64, SNES, NES, GBA, GBC, GB, NDS, PS1, GameCube).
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
      "args": ["${game}", "-cdp", "0", "-cdp-port-file", "${portFile}"]
    }
  ],
  "activationEvents": ["onOpenFile:*.mpk"],
  "main": "main.js",
  "contributes": {
    "configuration": { "title": "Nintendo 64", "properties": { "n64.example": { "type": "boolean", "default": false, "description": "…" } } },
    "launchConfigurations": [{ "name": "PX86: N64 game", "program": "${emulator:px86}", "args": ["${pickFile:Choose a game}", "-cdp", "0", "-cdp-port-file", "${portFile}"] }]
  }
}
```

- **`console.id`** is the id emulators describe the console with (`TargetDescription.system.id`), and gives the
  workspace extension: `.cd<id>` (`.cdn64`).
- **`console.firmware`**: what a new workspace asks for. `setting` names a setting holding the usual file (the PS2
  pack uses `ps2Emulator.bios`). Firmware is never downloaded or shipped.
- **`emulators`**: in order of preference. Where each one is on this machine is set once (Consoles view → Use
  Existing…) and kept in `console.emulatorPaths` (or in `pathSetting`, if given); workspaces start it as
  `${emulator:<id>}`, so a workspace can be shared between machines. `args` take the workspace placeholders:
  `${game}`, `${firmware:<name>}` (`${bios}`, `${nvram}`), `${workspaceDir}` and `${portFile}`.
- **`contributes.launchConfigurations`** are used until the user writes their own `console.launchConfigurations`.

## The script

`main` is an ES module, loaded only when one of its activation events happens:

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
`editors`, `statusBar`, `settings`, `notifications`, `input` (quick pick, input box), `emulators` (`path`,
`setPath`), `target` (`status`, `description`, `call(service, method, request)` for CDP) and `subscribe`.
Everything registered through `api` is taken back when the pack is disabled, reinstalled or uninstalled, without a
reload.
