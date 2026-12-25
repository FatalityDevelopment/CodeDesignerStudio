# The web build

The build before the native app: React in a browser or a WebView2 window, with a Node host. It still runs, but new
work goes into `native/`.

## web/src

| Folder | What |
|---|---|
| `base/` | Signals (state), storage, icons (`Codicon` for the chrome, `LucideIcon`: Code Designer's own icon table) |
| `platform/` | The registries features plug into: commands, keybindings, contributions (view containers, views, editor types, menus, status items), output channels, notifications, quick input, context menus |
| `workbench/` | The parts (title bar, activity bar, side bar, editor area, panel, status bar), the layout and the editor-group model |
| `contrib/` | Features. Each registers itself in `contrib/index.ts`: Explorer, Files (Monaco editors, saving, the hex view), Markdown, Settings, Output, Terminal, Keyboard Shortcuts, Welcome, Console (Run and Debug, the debugger's editors, cheats, CDS), Packs, Network (Packet Viewer), Online, Debug Commands, Cheats (Convert Cheat Codes), Chat, UI Control (Studio's MCP tools, Follow AI), MCP, Agents & Skills, Accounts, Presence (Discord) |

## Adding a feature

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

## As a Windows app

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
