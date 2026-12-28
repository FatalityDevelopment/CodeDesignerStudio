# Code Designer Studio

A VS Code-style workbench for the console emulators' debuggers. **The app is `native/`** (Rust + GPUI, one process):
new work goes there. It takes the debug protocol from `proto/` and the console packs from `packs/`. The TypeScript build
before it (`web/`, `server/`, `desktop/`) is a repository of its own, FatalityDevelopment/CodeDesignerStudioLegacy.
Features move over from the Code Designer VS Code extension (`F:\Projects\CodeDesigner\client\vscode`)
one at a time, rebuilt against Ps2Emulator's debug server (`proto/ps2debug.proto` in `../Ps2Emulator`), not PCSX2.
See README.md for the layout and how a feature registers itself.

## Rules for AI assistants

- **Commit identity:** the git author and committer of every commit are `TylerDev888 <212452325+TylerDev888@users.noreply.github.com>`.
  Claude/AI must not appear anywhere in the repository: not as author or committer, not in `Co-Authored-By`
  trailers, commit messages or PR descriptions. Set `git config user.name TylerDev888`, `git config user.email
  212452325+TylerDev888@users.noreply.github.com` and `git config commit.gpgsign false` before committing, and check with
  `git log -1 --format='%an <%ae> / %cn <%ce>'`.
- Run the checks before a commit (`native`: cargo fmt, clippy `-D warnings`, test, for the whole workspace).
  Every commit builds and passes on its own.
- **The workbench owns no feature.** Features live in `native/src/contrib/` and only use the registries in
  `platform/`; parts never import a feature.
- Look like VS Code: its command ids, default keybindings, codicons and `--vscode-*` theme tokens. Panels moved
  from the extension keep its look (they read the same tokens; `LucideIcon` is its icon table).
- No UI frameworks; small dependencies, exact versions. UI state per user goes through `base/storage.rs`.
- What the app listens on (the chat's MCP server, the bridge) can act for the user: keep it on loopback.
