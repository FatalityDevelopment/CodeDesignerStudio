//! Every feature registers itself here, in order (`web/src/contrib/index.ts`). A feature moved over from the web
//! build becomes one more `activate` call.

pub mod chat;
pub mod console;
pub mod debug_commands;
mod editor_commands;
pub mod explorer;
pub mod files;
pub mod hex;
mod map_editor;
mod markdown;
pub mod online;
pub mod output;
pub mod packs;
pub mod presence;
mod recent_folders;
mod search;
pub mod settings;
mod shipped_packs;
pub mod terminal;
pub mod welcome;
mod welcome_banner;
pub mod workbench_actions;

use gpui_kit::App;

pub fn activate_contributions(cx: &mut App) {
    settings::activate(cx);
    // Once settings.json is read: the colours every view draws code in.
    crate::platform::code_colors::activate(cx);
    workbench_actions::activate(cx);
    explorer::activate(cx);
    search::activate(cx);
    files::activate(cx);
    recent_folders::activate(cx);
    editor_commands::activate(cx);
    markdown::activate(cx);
    output::activate(cx);
    terminal::activate(cx);
    packs::activate(cx);
    map_editor::activate(cx);
    console::activate(cx);
    debug_commands::activate(cx);
    online::activate(cx);
    welcome::activate(cx);
    chat::activate(cx);
    presence::activate(cx);
    // After every container is registered.
    workbench_actions::activate_container_commands(cx);
    // Over the default keys, so after all of them.
    crate::platform::keybindings::load_user(cx);
    crate::platform::output::log(cx, "Code Designer Studio started");
}
