//! The title bar's menus, as the menu items in `web/src/platform/contributions.ts`: features add items by command
//! id into a menu, a group and an order; groups are separated, and the menus are rebuilt after every command so
//! check marks and disabled items stay current.

use std::rc::Rc;

use gpui_kit::{App, Global, Menu, MenuItem, SharedString};

use super::commands::{self, RunCommand, When};

/// The title bar's menus, in order (`MENUS` in the web build).
pub const MENUS: [(&str, &str); 8] = [
    ("file", "File"),
    ("edit", "Edit"),
    ("selection", "Selection"),
    ("view", "View"),
    ("go", "Go"),
    ("run", "Run"),
    ("terminal", "Terminal"),
    ("help", "Help"),
];

pub struct MenuEntry {
    pub menu: &'static str,
    pub command: SharedString,
    /// Menu text; the command's title when `None`.
    pub title: Option<SharedString>,
    pub group: &'static str,
    pub order: f32,
    pub checked: Option<When>,
}

impl MenuEntry {
    pub fn new(
        menu: &'static str,
        group: &'static str,
        order: f32,
        command: impl Into<SharedString>,
    ) -> Self {
        Self {
            menu,
            command: command.into(),
            title: None,
            group,
            order,
            checked: None,
        }
    }

    pub fn title(mut self, title: impl Into<SharedString>) -> Self {
        self.title = Some(title.into());
        self
    }

    pub fn checked(mut self, when: impl Fn(&App) -> bool + 'static) -> Self {
        self.checked = Some(Rc::new(when));
        self
    }
}

#[derive(Default)]
struct Registry {
    entries: Vec<MenuEntry>,
}

impl Global for Registry {}

pub fn register(cx: &mut App, entry: MenuEntry) {
    cx.default_global::<Registry>().entries.push(entry);
}

/// The menus as GPUI menus (each item runs its command through [`RunCommand`]).
pub fn build(cx: &App) -> Vec<Menu> {
    let entries = cx
        .try_global::<Registry>()
        .map(|r| &r.entries[..])
        .unwrap_or(&[]);
    MENUS
        .iter()
        .map(|(id, title)| {
            let mut items: Vec<&MenuEntry> = entries.iter().filter(|e| e.menu == *id).collect();
            items.sort_by(|a, b| a.group.cmp(b.group).then(a.order.total_cmp(&b.order)));
            let mut menu_items = Vec::new();
            let mut last_group = None;
            for entry in items {
                let Some(command) = commands::get(cx, &entry.command) else {
                    continue;
                };
                if last_group.is_some_and(|g| g != entry.group) {
                    menu_items.push(MenuItem::separator());
                }
                last_group = Some(entry.group);
                let label = entry.title.clone().unwrap_or_else(|| command.title.clone());
                let checked = entry.checked.as_ref().is_some_and(|when| when(cx));
                // GPUI's menus show only a chord's first key ("Ctrl+K" for Ctrl+K Ctrl+O); such items show none.
                let action = if super::keybindings::is_chord(cx, &entry.command) {
                    RunCommand::unbound(entry.command.clone())
                } else {
                    RunCommand::new(entry.command.clone())
                };
                menu_items.push(
                    MenuItem::action(label, action)
                        .checked(checked)
                        .disabled(!command.is_enabled(cx)),
                );
            }
            Menu {
                name: (*title).into(),
                items: menu_items,
                disabled: false,
            }
        })
        .collect()
}

/// Rebuilds the menus (after a command ran, or a feature changed something a check mark shows).
pub fn refresh(cx: &mut App) {
    crate::workbench::title_bar::reload_menus(cx);
}
