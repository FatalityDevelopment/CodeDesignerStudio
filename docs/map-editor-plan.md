# The Map Editor in Code Designer Studio

SOCOM Map Builder (its own repository: a C# server, a React and three.js page, a desktop window) moves into Studio's
native app, rewritten in Rust. This is what goes where, in which order, and how each step is checked.

## Decisions

**An extension pack.** `packs/map-editor/extension.json` describes it as `packs/ps2/console.json` describes a console:
its id, name, version, what it contributes (settings, file editors) and the Rust feature behind it (`"feature":
"map-editor"`). It is listed with the consoles' packs, with a page of its own, Enable / Disable, and settings. Disabled,
it takes its views, commands, editors and MCP server with it.

The code itself is compiled into Studio. GPUI has no stable binary interface for plugins loaded at run time, so an
extension pack names a feature Studio was built with; one naming a feature this build lacks is listed with that problem.

**Two layers.**

| Where | What |
| --- | --- |
| `native/crates/map-editor` | File formats, packages, edits, undo, saving, the 3D renderer. No GPUI: it builds and tests in seconds. |
| `native/src/contrib/map_editor/` | The editor page, its views, commands and AI tools, on Studio's registries. |

**Its MCP server is one of Studio's.** Studio's executable already serves the `studio` server to the chat over stdio.
An AI tool can now name the server it belongs to; Map Editor's go to `map-editor`, which is served by the same
executable, is listed on the MCP Servers page (check, tools, In chat) and is given to the chat. Tools keep Map Builder's
names (`assets_open`, `assets_edit` …) and arguments, so what was written for it still reads right.

**What does not move.** The AI activity panel and its `reason` argument, the page tools (`ui_*`: Studio has its own),
the web server, sign-in, the desktop window, and the file browser (Studio's Explorer). Chat shows the work.

**The 3D view is drawn by the CPU**, across all cores, into an image GPUI shows. GPUI offers no surface for one's own
GPU drawing on Windows. The renderer is behind one function (`render::draw`), so a GPU one can take its place.

## Steps

1. **Foundation** (done): extension packs; MCP servers beside `studio`; the crate with ZDB, ZED, GEO, CLUTTER, MPS, models,
   textures, packages, edits, undo and redo, saving; the Map Editor page with its 3D view, outliner and inspector;
   the `assets_*` tools for maps.
2. **The rest of the map** (done, but for characters at their start points, which need step 4): collision, map tables, action regions, mission scripts, zone paths, the minimap, texture
   animation, prefabs, the scatter brush, multiple selection, snapping, measuring.
3. **Models and textures** (done, but for skin weights, which need step 4): model editor (vertices, UVs, painting, materials, skin), import and export (OBJ, PNG),
   conversion between games.
4. **Animations and characters**: ZANIM, motion clips, rigs, weapons and characters libraries.
5. **Other games**: SOCOM 1, SOCOM 3 and Combined Assault, Fireteam Bravo, GTA San Andreas, Star Wars Battlefront.
6. **Discs**: ISO browsing and patching, memory card packs, playing the edited map in the emulator Studio debugs.

Map Builder stays usable until step 6; nothing is taken out of it.

## Checks

- The crate's tests use made-up packages built in code, never a game's files.
- What the crate writes is compared byte for byte with what the C# code writes for the same edits, on the made-up
  package.
- `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace`.
