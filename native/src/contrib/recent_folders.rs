//! The folders opened last (VS Code's File › Open Recent), newest first, kept per user: the Welcome page lists them
//! and Open Recent… picks one.

use std::path::{Path, PathBuf};

use gpui_kit::{App, Window};
use serde_json::Value;

use crate::{
    base::{gone, storage},
    platform::{
        commands::{self, Command, RunCommand},
        menus::{self, MenuEntry},
        notifications,
    },
    workbench::quick_input::{self, QuickPickItem},
};

const KEY: &str = "workspace.recentFolders";
const MOST: usize = 20;
const OPEN: &str = "workbench.action.openRecent";
const REMOVE: &str = "workbench.action.removeFromRecentlyOpened";

fn same(a: &Path, b: &Path) -> bool {
    let plain = |p: &Path| {
        p.to_string_lossy()
            .to_lowercase()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_owned()
    };
    plain(a) == plain(b)
}

pub fn list() -> Vec<PathBuf> {
    storage::get(KEY)
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| p.as_str().map(PathBuf::from))
        .collect()
}

fn save(list: &[PathBuf]) {
    let list: Vec<Value> = list
        .iter()
        .map(|p| p.display().to_string().into())
        .collect();
    storage::set(KEY, list);
}

/// Puts a folder first: it was opened now.
pub fn opened(path: &Path) {
    let mut list = list();
    list.retain(|p| !same(p, path));
    list.insert(0, path.to_owned());
    list.truncate(MOST);
    save(&list);
}

pub fn remove(path: &Path, cx: &mut App) {
    let mut list = list();
    list.retain(|p| !same(p, path));
    save(&list);
    cx.refresh_windows();
}

/// Opens one again, unless it is gone (its drive may come back, so it stays in the list).
pub fn open(path: PathBuf, cx: &mut App) {
    let wanted = path.clone();
    let there = cx
        .background_executor()
        .spawn(async move { wanted.is_dir() });
    cx.spawn(async move |cx| {
        let there = there.await;
        cx.update(|cx| {
            if there {
                super::files::open_folder(path, cx);
                return;
            }
            let text = format!("{} is not there any more.", path.display());
            notifications::with_action(cx, text, "Remove from Recent", move |_, cx| {
                remove(&path, cx)
            });
        });
    })
    .detach();
}

/// The folder's own name, and the folder it is in.
pub fn name_and_place(path: &Path) -> (String, String) {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string());
    let place = path
        .parent()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    (name, place)
}

fn pick(placeholder: &'static str, command: &'static str, window: &mut Window, cx: &mut App) {
    let list = list();
    gone::look(cx, list.iter().cloned());
    let items = list
        .iter()
        .map(|path| {
            let (name, place) = name_and_place(path);
            let missing = if gone::is_gone(cx, path) {
                "  (missing)"
            } else {
                ""
            };
            QuickPickItem {
                label: format!("{name}  {place}{missing}").into(),
                keys: None,
                keywords: vec![path.display().to_string().into()],
                run: RunCommand::with_arg(command, path.display().to_string()),
            }
        })
        .collect();
    quick_input::show(placeholder, items, window, cx);
}

pub fn activate(cx: &mut App) {
    // The folder reopened at startup was opened before this list was kept.
    if list().is_empty()
        && let Some(folder) = super::files::folder(cx)
    {
        opened(&folder);
    }
    let any = |_: &App| !list().is_empty();
    commands::register(
        cx,
        Command::with_arg(OPEN, "Open Recent…", |arg, window, cx| match arg {
            Some(path) => open(PathBuf::from(path.to_string()), cx),
            None => pick("Open which folder?", OPEN, window, cx),
        })
        .category("File")
        .enabled(any),
    );
    commands::register(
        cx,
        Command::with_arg(
            REMOVE,
            "Remove from Recently Opened…",
            |arg, window, cx| match arg {
                Some(path) => remove(Path::new(path.as_ref()), cx),
                None => pick("Remove which folder from the list?", REMOVE, window, cx),
            },
        )
        .category("File")
        .enabled(any),
    );
    menus::register(cx, MenuEntry::new("file", "2_open", 3., OPEN));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_each_folder_once_the_newest_first() {
        for i in 0..MOST + 3 {
            opened(Path::new(&format!("C:\\work\\{i}")));
        }
        opened(Path::new("c:/WORK/10/"));
        let list = list();
        assert_eq!(list.len(), MOST);
        assert_eq!(list[0], Path::new("c:/WORK/10/"));
        assert_eq!(list.iter().filter(|p| same(p, &list[0])).count(), 1);
        assert_eq!(
            name_and_place(Path::new("C:\\work\\game")),
            ("game".to_owned(), "C:\\work".to_owned())
        );
        assert_eq!(name_and_place(Path::new("C:\\")).0, "C:\\");
    }
}
