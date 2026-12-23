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
    /// In this submenu of the menu (one [`register_submenu`] made), not in the menu itself.
    pub submenu: Option<&'static str>,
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
            submenu: None,
        }
    }

    /// Put in the submenu `id` of its menu (View › Emulator), sorted there by its group and order.
    pub fn in_submenu(mut self, id: &'static str) -> Self {
        self.submenu = Some(id);
        self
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

/// A submenu: where it sits in its menu, and its title.
struct Submenu {
    menu: &'static str,
    id: &'static str,
    title: SharedString,
    group: &'static str,
    order: f32,
}

#[derive(Default)]
struct Registry {
    entries: Vec<MenuEntry>,
    submenus: Vec<Submenu>,
}

impl Global for Registry {}

pub fn register(cx: &mut App, entry: MenuEntry) {
    cx.default_global::<Registry>().entries.push(entry);
}

/// A submenu `id` in `menu`, at `group` and `order` among its items; entries go in with
/// [`MenuEntry::in_submenu`]. One left empty is not shown.
pub fn register_submenu(
    cx: &mut App,
    menu: &'static str,
    group: &'static str,
    order: f32,
    id: &'static str,
    title: impl Into<SharedString>,
) {
    cx.default_global::<Registry>().submenus.push(Submenu {
        menu,
        id,
        title: title.into(),
        group,
        order,
    });
}

/// What a submenu lists, by group and order: each command and the title it has there.
pub fn submenu_entries(cx: &App, menu: &str, id: &str) -> Vec<(SharedString, SharedString)> {
    let Some(registry) = cx.try_global::<Registry>() else {
        return Vec::new();
    };
    let mut entries: Vec<&MenuEntry> = registry
        .entries
        .iter()
        .filter(|e| e.menu == menu && e.submenu == Some(id))
        .collect();
    entries.sort_by(|a, b| a.group.cmp(b.group).then(a.order.total_cmp(&b.order)));
    entries
        .into_iter()
        .filter_map(|e| {
            let title = match &e.title {
                Some(t) => t.clone(),
                None => commands::get(cx, &e.command)?.title.clone(),
            };
            Some((e.command.clone(), title))
        })
        .collect()
}

/// What a menu lists: a command, or a submenu.
enum Slot<'a> {
    Entry(&'a MenuEntry),
    Submenu(&'a Submenu),
}

impl Slot<'_> {
    fn place(&self) -> (&'static str, f32) {
        match self {
            Slot::Entry(e) => (e.group, e.order),
            Slot::Submenu(s) => (s.group, s.order),
        }
    }
}

/// `slots` as menu items, sorted by group and order, a separator between groups.
fn items(cx: &App, registry: &Registry, mut slots: Vec<Slot>) -> Vec<MenuItem> {
    slots.sort_by(|a, b| {
        let (ga, oa) = a.place();
        let (gb, ob) = b.place();
        ga.cmp(gb).then(oa.total_cmp(&ob))
    });
    let mut menu_items = Vec::new();
    let mut last_group = None;
    for slot in slots {
        let (group, _) = slot.place();
        let item = match slot {
            Slot::Entry(entry) => {
                let Some(command) = commands::get(cx, &entry.command) else {
                    continue;
                };
                let label = entry.title.clone().unwrap_or_else(|| command.title.clone());
                let checked = entry.checked.as_ref().is_some_and(|when| when(cx));
                // GPUI's menus show only a chord's first key ("Ctrl+K" for Ctrl+K Ctrl+O); such items show none.
                let action = if super::keybindings::is_chord(cx, &entry.command) {
                    RunCommand::unbound(entry.command.clone())
                } else {
                    RunCommand::new(entry.command.clone())
                };
                MenuItem::action(label, action)
                    .checked(checked)
                    .disabled(!command.is_enabled(cx))
            }
            Slot::Submenu(sub) => {
                let inner = registry
                    .entries
                    .iter()
                    .filter(|e| e.menu == sub.menu && e.submenu == Some(sub.id))
                    .map(Slot::Entry)
                    .collect();
                let inner = items(cx, registry, inner);
                if inner.is_empty() {
                    continue;
                }
                MenuItem::submenu(Menu {
                    name: sub.title.clone(),
                    items: inner,
                    disabled: false,
                })
            }
        };
        if last_group.is_some_and(|g| g != group) {
            menu_items.push(MenuItem::separator());
        }
        last_group = Some(group);
        menu_items.push(item);
    }
    menu_items
}

/// The menus as GPUI menus (each item runs its command through [`RunCommand`]).
pub fn build(cx: &App) -> Vec<Menu> {
    let empty = Registry::default();
    let registry = cx.try_global::<Registry>().unwrap_or(&empty);
    MENUS
        .iter()
        .map(|(id, title)| {
            let slots = registry
                .entries
                .iter()
                .filter(|e| e.menu == *id && e.submenu.is_none())
                .map(Slot::Entry)
                .chain(
                    registry
                        .submenus
                        .iter()
                        .filter(|s| s.menu == *id)
                        .map(Slot::Submenu),
                )
                .collect();
            Menu {
                name: (*title).into(),
                items: items(cx, registry, slots),
                disabled: false,
            }
        })
        .collect()
}

/// Rebuilds the menus (after a command ran, or a feature changed something a check mark shows).
pub fn refresh(cx: &mut App) {
    crate::workbench::title_bar::reload_menus(cx);
}
