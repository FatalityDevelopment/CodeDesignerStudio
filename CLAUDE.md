# Code Designer Studio

A VS Code-style workbench (React + TypeScript, `web/`) with a small Node host (`server/`) for Ps2Emulator's
debugger. Features move over from the Code Designer VS Code extension (`F:\Projects\CodeDesigner\client\vscode`)
one at a time, rebuilt against Ps2Emulator's debug server (`proto/ps2debug.proto` in `../Ps2Emulator`), not PCSX2.
See README.md for the layout and how a feature registers itself.

## Rules for AI assistants

- **Commit identity:** the git author and committer of every commit are `TylerDev888 <212452325+TylerDev888@users.noreply.github.com>`.
  Claude/AI must not appear anywhere in the repository: not as author or committer, not in `Co-Authored-By`
  trailers, commit messages or PR descriptions. Set `git config user.name TylerDev888`, `git config user.email
  212452325+TylerDev888@users.noreply.github.com` and `git config commit.gpgsign false` before committing, and check with
  `git log -1 --format='%an <%ae> / %cn <%ce>'`.
- Run the checks before every commit (`web`: typecheck, test, build; `server`: typecheck, test; `desktop`: cargo
  fmt, clippy `-D warnings`, test). Every commit builds and passes on its own.
- **The workbench owns no feature.** Features live in `web/src/contrib/<feature>/` and only use the registries in
  `platform/`; parts never import a feature.
- Look like VS Code: its command ids, default keybindings, codicons and `--vscode-*` theme tokens. Panels moved
  from the extension keep its look (they read the same tokens; `LucideIcon` is its icon table).
- No UI frameworks; small dependencies, exact versions. UI state per user goes through `base/storage.ts`.
- The server is a shell host: keep it on loopback, and keep every route behind `isAllowedRequest`.
