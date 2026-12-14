# Code Designer Studio, native

The workbench drawn natively with [GPUI](https://gpui.rs) (Zed's UI framework) and
[gpui-component](https://github.com/longbridge/gpui-kit): one process, no browser window, no Node server.
It looks like the web build (`web/`): the same `--vscode-*` colours (`src/theme.rs`), sizes, codicons and
VS Code command ids and keys.

## Layout

The same split as `web/src`:

- `src/base`: no workbench knowledge (icons, per-user UI storage in `%APPDATA%\CodeDesignerStudio\native-state.json`).
- `src/platform`: the registries: commands, keybindings, menus, view containers and views, editor types,
  status bar items, output channels.
- `src/workbench`: renders what is registered (title bar and menus, activity bar, side bar, editor tabs,
  panel, status bar, quick input). It owns no feature.
- `src/contrib`: every feature, each registering itself in `contrib/mod.rs` and using only `platform`
  (and the workbench's editor service).

## What works

- Menus (File, Edit, Selection, View, Go, Terminal, Help) with keybindings and check marks, the command
  palette (F1, Ctrl+Shift+P) over the command center, and Quick Open (Ctrl+P).
- Open File / Open Folder (Windows' own dialogs), the Explorer tree, Open Editors, New File / New Folder.
- A code editor per file (Tree-sitter highlighting, find, undo), preview tabs, dirty dots, Save / Save As /
  Save All / Revert, asking before closing unsaved changes; binary files in a hex view.
- Editor groups: Split Editor (Ctrl+\), Ctrl+1/2/3, Close All Editors in Group.
- Settings (Ctrl+,) and Keyboard Shortcuts (Ctrl+K Ctrl+S) editors. Settings live in the same
  `%APPDATA%\CodeDesignerStudio\settings.json` as the web build's, edited in place so comments survive.
- Output panel with channels; integrated terminals (ConPTY through `alacritty_terminal`) with PowerShell,
  Command Prompt or Git Bash.
- Layout toggles (Ctrl+B, Ctrl+J, maximise panel, status bar), resizable side bar and panel, all remembered.

Run and Debug and Consoles have their panes, but the debugger, packs, chat and the rest of `web/src/contrib`
have not moved over yet.

For trying a command at startup (development): `STUDIO_RUN_COMMAND=<command id>`, with `STUDIO_RUN_ARG` for
its argument (`workbench.action.files.openPath` and a path).

## Build

GPUI needs Rust 1.100 (`rust-toolchain.toml` pins it for this folder). The build output is large; on this
machine it goes to F:

```powershell
$env:CARGO_TARGET_DIR = 'F:\studio-native-target'; cargo build --release
```

The program is `F:\studio-native-target\release\CodeDesignerStudioNative.exe`.
