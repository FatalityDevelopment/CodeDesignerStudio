# Code Designer Studio

A standalone PlayStation 2 debugger workbench for [Ps2Emulator](../Ps2Emulator), built to look and work like
VS Code: title bar with menus and command centre, activity bar, side bar views, editor groups with tabs and
splits, a bottom panel with Output and integrated terminals, a status bar, the command palette and keybindings.

It replaces the Code Designer VS Code extension one feature at a time. The extension carries a lot that only
makes sense for PCSX2; here each feature is rebuilt cleanly against Ps2Emulator's debug server, starting with the
debugger and its memory regions.

## What works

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

## Layout

```
web/      React 18 + TypeScript + Vite: the workbench (no UI framework; VS Code's codicons and theme tokens)
server/   Node: the local host. Integrated terminals (node-pty over WebSockets) and, after a build, the app
```

A desktop wrapper (a WebView2 window that starts the server, as Map Builder's) comes later.

### web/src

| Folder | What |
|---|---|
| `base/` | Signals (state), storage, icons (`Codicon` for the chrome, `LucideIcon`: Code Designer's own icon table) |
| `platform/` | The registries features plug into: commands, keybindings, contributions (view containers, views, editor types, menus, status items), output channels, notifications, quick input, context menus |
| `workbench/` | The parts (title bar, activity bar, side bar, editor area, panel, status bar), the layout and the editor-group model |
| `contrib/` | Features. Each registers itself in `contrib/index.ts`: Explorer, Files (Monaco editors, saving, the hex view), Markdown, Settings, Output, Terminal, Keyboard Shortcuts, Welcome |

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

Node 23.6 or later (the server runs its TypeScript directly).

```powershell
cd server; npm install; npm start        # http://127.0.0.1:5181, terminals
cd web; npm install; npm run dev         # http://127.0.0.1:5180, proxies /api to the server
```

Or `npm run build` in `web/` and open the server's address alone.

The server listens on loopback only and refuses requests whose `Host` or browser `Origin` is not the workbench's
own (a terminal is a shell; another web page must not be able to open one).

## Checks

```powershell
cd web; npm run typecheck; npm test; npm run build
cd server; npm run typecheck; npm test
```

## Licence

GPL-3.0 (`LICENSE.txt`). Codicons are © Microsoft, CC BY 4.0; Lucide icons are ISC.
