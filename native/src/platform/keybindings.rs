//! Keybindings by command id with VS Code's key syntax (`ctrl+shift+p`), as `web/src/platform/keybindings.ts`.

use std::collections::HashMap;

use gpui_kit::{App, Global, KeyBinding, SharedString};

use super::commands::RunCommand;

/// VS Code's `ctrl+shift+p` as GPUI's `ctrl-shift-p` (a chord's parts are space separated in both).
fn to_gpui(key: &str) -> String {
    key.split(' ')
        .map(|part| part.replace('+', "-"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// A key as VS Code shows it on Windows: `ctrl+k ctrl+o` is "Ctrl+K Ctrl+O".
pub fn format(key: &str) -> String {
    key.split(' ')
        .map(|chord| {
            chord
                .split('+')
                .map(|k| match k {
                    "ctrl" => "Ctrl".to_owned(),
                    "shift" => "Shift".to_owned(),
                    "alt" => "Alt".to_owned(),
                    "win" | "meta" | "cmd" => "Win".to_owned(),
                    "pageup" => "PageUp".to_owned(),
                    "pagedown" => "PageDown".to_owned(),
                    "enter" => "Enter".to_owned(),
                    "tab" => "Tab".to_owned(),
                    "escape" => "Escape".to_owned(),
                    other => {
                        let mut c = other.chars();
                        match c.next() {
                            Some(first) => first.to_uppercase().chain(c).collect(),
                            None => String::new(),
                        }
                    }
                })
                .collect::<Vec<_>>()
                .join("+")
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every command's keys, in the order registered (the first is its main key).
#[derive(Default)]
pub struct Keys {
    pub by_command: HashMap<SharedString, Vec<String>>,
    /// (key, command) in registration order, for the keybindings editor.
    pub all: Vec<(String, SharedString)>,
}

impl Global for Keys {}

/// Binds `key` to run `command` anywhere in the workbench. Focused widgets with their own binding for the same
/// key (the text editor's Ctrl+Z) win, as in VS Code.
pub fn register(cx: &mut App, key: &str, command: &str) {
    let keys = cx.default_global::<Keys>();
    keys.by_command
        .entry(SharedString::from(command.to_owned()))
        .or_default()
        .insert(0, key.to_owned());
    keys.all
        .push((key.to_owned(), SharedString::from(command.to_owned())));
    // GPUI keeps keystroke strings for the program's life; bindings are registered once at startup.
    let gpui_keys: &'static str = Box::leak(to_gpui(key).into_boxed_str());
    cx.bind_keys([KeyBinding::new(
        gpui_keys,
        RunCommand::new(command.to_owned()),
        None,
    )]);
}

/// Binds `key` to run `command` while a widget of `context` has focus ("Input": the text editor), ahead of that
/// widget's own binding for the key (Expand Selection over the editor's Shift+Alt+Right).
pub fn register_in(cx: &mut App, key: &str, command: &str, context: &'static str) {
    let keys = cx.default_global::<Keys>();
    keys.by_command
        .entry(SharedString::from(command.to_owned()))
        .or_default()
        .insert(0, key.to_owned());
    keys.all
        .push((key.to_owned(), SharedString::from(command.to_owned())));
    let gpui_keys: &'static str = Box::leak(to_gpui(key).into_boxed_str());
    cx.bind_keys([KeyBinding::new(
        gpui_keys,
        RunCommand::new(command.to_owned()),
        Some(context),
    )]);
}

/// The command's main key, as VS Code shows it.
pub fn label(cx: &App, command: &str) -> Option<String> {
    cx.try_global::<Keys>()?
        .by_command
        .get(command)?
        .first()
        .map(|k| format(k))
}

/// Whether the command's main key is a chord (two keystrokes), which GPUI-drawn hints cannot show in full.
pub fn is_chord(cx: &App, command: &str) -> bool {
    cx.try_global::<Keys>()
        .and_then(|k| k.by_command.get(command)?.first().map(|k| k.contains(' ')))
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::{format, to_gpui};

    #[test]
    fn converts_vs_code_keys() {
        assert_eq!(to_gpui("ctrl+shift+p"), "ctrl-shift-p");
        assert_eq!(to_gpui("ctrl+`"), "ctrl-`");
        assert_eq!(to_gpui("ctrl+k ctrl+s"), "ctrl-k ctrl-s");
        assert_eq!(to_gpui("f1"), "f1");
    }

    #[test]
    fn formats_keys_as_vs_code_shows_them() {
        assert_eq!(format("ctrl+k ctrl+o"), "Ctrl+K Ctrl+O");
        assert_eq!(format("ctrl+shift+`"), "Ctrl+Shift+`");
        assert_eq!(format("ctrl+pagedown"), "Ctrl+PageDown");
        assert_eq!(format("f1"), "F1");
    }
}
