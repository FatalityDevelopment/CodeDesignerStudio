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
mod releases;
mod search;
pub mod settings;
mod shipped_packs;
pub mod terminal;
pub mod welcome;
mod welcome_banner;
mod welcome_hud;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::platform::configuration::{Configuration, Kind};

    #[gpui_kit::test]
    fn every_settings_text_field_shows_what_to_write(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            gpui_kit::component::init(cx);
            settings::register_core_settings(cx);
            chat::register_settings(cx);
            console::register_settings(cx);
            packs::activate(cx);
            map_editor::activate(cx);
            online::activate(cx);
            let settings: Vec<_> = cx
                .global::<Configuration>()
                .sections
                .iter()
                .flat_map(|s| &s.settings)
                .collect();
            assert!(settings.iter().any(|s| s.key == "ps2Online.briefingRooms"));
            for s in settings {
                match s.kind {
                    Kind::String | Kind::Number { .. } => {
                        assert!(!s.placeholder().trim().is_empty(), "{}", s.key)
                    }
                    Kind::Json if !s.example.is_empty() => {
                        let example = serde_json::from_str(s.example);
                        let example: serde_json::Value =
                            example.unwrap_or_else(|e| panic!("{}: {e}", s.key));
                        assert_eq!(example.is_array(), s.default.is_array(), "{}", s.key);
                    }
                    Kind::Json => panic!("{} has no example", s.key),
                    _ => {}
                }
            }
        });
    }
}
