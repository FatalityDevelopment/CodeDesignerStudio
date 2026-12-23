//! The Explorer (`web/src/contrib/explorer/explorer.tsx`, `files/explorerTree.tsx`): Open Editors, and the open
//! folder's tree, or "No Folder Opened" with an Open Folder button.
//! Single-click opens a file as a preview, double-click keeps it; folders expand in place.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use gpui_kit::{
    AnyElement, App, AppContext, AsyncApp, ClickEvent, Context, Entity, Global, InteractiveElement,
    IntoElement, ParentElement, Render, SharedString, StatefulInteractiveElement, Styled,
    WeakEntity, Window, div, prelude::FluentBuilder, px, relative,
};

use super::files;
use crate::{
    base::icons::{self, icon16},
    platform::{
        commands::{self, Command},
        contributions::{self, Location, View, ViewContainer},
        keybindings,
    },
    theme,
    workbench::{self, editors, parts},
};

/// The names the tree and Quick Open leave out (`files.exclude`).
pub fn excluded_names(cx: &App) -> Vec<String> {
    match crate::platform::configuration::get(cx, "files.exclude") {
        serde_json::Value::Array(list) => list
            .into_iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

pub fn is_excluded(name: &str, excluded: &[String]) -> bool {
    excluded.iter().any(|e| e == name)
}

struct Entry {
    path: PathBuf,
    name: SharedString,
    is_dir: bool,
}

/// How often the folders shown are looked at for changes made elsewhere.
const LOOK: Duration = Duration::from_secs(2);

/// When something was last added to, removed from or renamed in a folder; None when it is gone.
fn changed_at(folder: &Path) -> Option<SystemTime> {
    std::fs::metadata(folder).and_then(|m| m.modified()).ok()
}

/// The folders of those read at these times that are not as they were.
fn stale(read: Vec<(PathBuf, Option<SystemTime>)>) -> Vec<PathBuf> {
    read.into_iter()
        .filter(|(path, at)| changed_at(path) != *at)
        .map(|(path, _)| path)
        .collect()
}

pub struct ExplorerTree {
    root: Option<PathBuf>,
    expanded: HashSet<PathBuf>,
    children: HashMap<PathBuf, (Option<SystemTime>, Vec<Entry>)>,
    selected: Option<PathBuf>,
    excluded: Vec<String>,
}

struct Tree(Entity<ExplorerTree>);
impl Global for Tree {}

fn tree(cx: &mut App) -> Entity<ExplorerTree> {
    if let Some(t) = cx.try_global::<Tree>() {
        return t.0.clone();
    }
    let entity = cx.new(|cx| {
        cx.spawn(ExplorerTree::follow_disk).detach();
        ExplorerTree {
            root: None,
            expanded: HashSet::new(),
            children: HashMap::new(),
            selected: None,
            excluded: Vec::new(),
        }
    });
    cx.set_global(Tree(entity.clone()));
    entity
}

pub fn set_root(root: Option<PathBuf>, cx: &mut App) {
    tree(cx).update(cx, |t, cx| {
        t.root = root;
        t.expanded.clear();
        t.children.clear();
        t.selected = None;
        cx.notify();
    });
}

/// Re-reads every expanded folder (after a save or Refresh).
pub fn refresh(cx: &mut App) {
    tree(cx).update(cx, |t, cx| {
        t.children.clear();
        cx.notify();
    });
}

fn read_dir(path: &Path, excluded: &[String]) -> Vec<Entry> {
    let Ok(read) = std::fs::read_dir(path) else {
        return Vec::new();
    };
    let mut entries: Vec<Entry> = read
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            (!is_excluded(&name, excluded)).then(|| Entry {
                path: e.path(),
                is_dir: e.file_type().is_ok_and(|t| t.is_dir()),
                name: name.into(),
            })
        })
        .collect();
    // Folders first, then names case-insensitively, as VS Code sorts by default.
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    entries
}

impl ExplorerTree {
    /// Reads the folders again that change on disk: what a build, git or Claude adds and removes shows by itself.
    async fn follow_disk(this: WeakEntity<Self>, cx: &mut AsyncApp) {
        loop {
            cx.background_executor().timer(LOOK).await;
            let Ok(read) = this.update(cx, |this, _| {
                let read = this.children.iter();
                read.map(|(path, (at, _))| (path.clone(), *at)).collect()
            }) else {
                return;
            };
            let stale = cx.background_executor().spawn(async { stale(read) }).await;
            if stale.is_empty() {
                continue;
            }
            let _ = this.update(cx, |this, cx| {
                for path in stale {
                    this.children.remove(&path);
                }
                cx.notify();
            });
        }
    }

    fn children(&mut self, path: &Path) -> &[Entry] {
        let excluded = &self.excluded;
        let (_, entries) = self.children.entry(path.to_path_buf()).or_insert_with(|| {
            // The time first: what changes while it is read is seen the next time.
            (changed_at(path), read_dir(path, excluded))
        });
        entries
    }

    /// The visible rows: (depth, path, name, is_dir).
    fn rows(&mut self) -> Vec<(usize, PathBuf, SharedString, bool)> {
        let mut rows = Vec::new();
        let Some(root) = self.root.clone() else {
            return rows;
        };
        let mut stack: Vec<(usize, PathBuf)> = vec![(0, root)];
        // Depth-first, children in order: walk with an explicit stack of pending entries.
        fn walk(
            t: &mut ExplorerTree,
            dir: &Path,
            depth: usize,
            rows: &mut Vec<(usize, PathBuf, SharedString, bool)>,
        ) {
            let entries: Vec<(PathBuf, SharedString, bool)> = t
                .children(dir)
                .iter()
                .map(|e| (e.path.clone(), e.name.clone(), e.is_dir))
                .collect();
            for (path, name, is_dir) in entries {
                let expanded = is_dir && t.expanded.contains(&path);
                rows.push((depth, path.clone(), name, is_dir));
                if expanded {
                    walk(t, &path, depth + 1, rows);
                }
            }
        }
        if let Some((_, root)) = stack.pop() {
            walk(self, &root, 0, &mut rows);
        }
        rows
    }
}

impl Render for ExplorerTree {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let excluded = excluded_names(cx);
        if excluded != self.excluded {
            self.excluded = excluded;
            self.children.clear();
        }
        let rows = self.rows();
        let selected = self.selected.clone();
        div()
            .flex()
            .flex_col()
            .pb(px(8.))
            .children(
                rows.into_iter()
                    .enumerate()
                    .map(|(ix, (depth, path, name, is_dir))| {
                        let expanded = is_dir && self.expanded.contains(&path);
                        let is_selected = selected.as_ref() == Some(&path);
                        let active =
                            !is_dir && editors::is_active_resource(cx, &path.display().to_string());
                        let p = path.clone();
                        // A folder that opens in an editor (a folder memory card) shows that one's icon.
                        let own = is_dir
                            .then(|| contributions::folder_editor(cx, &path))
                            .flatten();
                        parts::list_row(("explorer-row", ix), is_selected || active, is_selected)
                            .pl(px(8. + depth as f32 * 8.))
                            .gap(px(4.))
                            .child(if is_dir {
                                icon16(if expanded {
                                    icons::CHEVRON_DOWN
                                } else {
                                    icons::CHEVRON_RIGHT
                                })
                                .into_any_element()
                            } else {
                                div().w(px(16.)).flex_none().into_any_element()
                            })
                            .child(if let Some(input) = &own {
                                icon16(input.icon).into_any_element()
                            } else if is_dir {
                                icon16(if expanded {
                                    icons::FOLDER_OPENED
                                } else {
                                    icons::FOLDER
                                })
                                .into_any_element()
                            } else {
                                icon16(icons::FILE)
                                    .text_color(theme::description_foreground())
                                    .into_any_element()
                            })
                            .child(div().overflow_hidden().text_ellipsis().child(name))
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                this.selected = Some(p.clone());
                                if is_dir {
                                    // Such a folder opens with a double click, whose first one is undone here.
                                    if !this.expanded.remove(&p) {
                                        this.expanded.insert(p.clone());
                                    }
                                    cx.notify();
                                    if event.click_count() == 2
                                        && let Some(input) = own.clone()
                                    {
                                        window.defer(cx, move |window, cx| {
                                            editors::open_editor(input, true, window, cx)
                                        });
                                    }
                                } else {
                                    let path = p.clone();
                                    // Previews (single-click) only while workbench.editor.enablePreview is on.
                                    let pinned = event.click_count() >= 2
                                        || !crate::platform::configuration::get_bool(
                                            cx,
                                            "workbench.editor.enablePreview",
                                        );
                                    cx.notify();
                                    window.defer(cx, move |window, cx| {
                                        files::open_file(&path, pinned, window, cx)
                                    });
                                }
                            }))
                    }),
            )
    }
}

type OpenEditorRow = (
    usize,
    usize,
    SharedString,
    Option<SharedString>,
    icons::Glyph,
    bool,
    bool,
    bool,
);

/// Open Editors: every group's tabs, under "Group 1", "Group 2" headings when there is more than one group.
fn open_editors_view(cx: &mut App) -> AnyElement {
    let (groups, rows): (usize, Vec<OpenEditorRow>) = workbench::read(cx, |wb, cx| {
        let rows = wb
            .groups
            .iter()
            .enumerate()
            .flat_map(|(g, group)| {
                group.editors.iter().enumerate().map(move |(ix, e)| {
                    let active = wb.active_group == g && group.active == Some(ix);
                    (
                        g,
                        ix,
                        e.input.title.clone(),
                        e.input.description.clone(),
                        e.input.icon,
                        active,
                        e.is_dirty(cx),
                        e.pinned,
                    )
                })
            })
            .collect();
        (wb.groups.len(), rows)
    })
    .unwrap_or_default();
    let mut list = div().flex().flex_col();
    let mut last_group = None;
    for (g, ix, title, desc, glyph, active, dirty, pinned) in rows {
        if groups > 1 && last_group != Some(g) {
            last_group = Some(g);
            list = list.child(
                div()
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .pl(px(20.))
                    .text_size(px(11.))
                    .font_weight(gpui_kit::FontWeight::BOLD)
                    .child(format!("GROUP {}", g + 1)),
            );
        }
        let row = {
            let group: SharedString = format!("open-editor-{g}-{ix}").into();
            parts::list_row(
                SharedString::from(format!("open-editor-{g}-{ix}")),
                active,
                false,
            )
            .group(group.clone())
            .pl(px(4.))
            .child(
                div()
                    .id(("open-editor-close", ix))
                    .size(px(20.))
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .rounded(px(5.))
                    .when(!dirty && !active, |d| {
                        d.invisible().group_hover(group, |s| s.visible())
                    })
                    .hover(|s| s.bg(theme::toolbar_hover()))
                    .child(icon16(if dirty {
                        icons::CIRCLE_FILLED
                    } else {
                        icons::CLOSE
                    }))
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        editors::close_editor(g, ix, window, cx);
                    }),
            )
            .child(icon16(glyph))
            .child(div().when(!pinned, |d| d.italic()).child(title))
            .when_some(desc, |d, desc| {
                d.child(
                    div()
                        .text_size(px(12.))
                        .text_color(theme::description_foreground())
                        .child(desc),
                )
            })
            .on_click(move |_, window, cx| editors::activate(g, ix, window, cx))
        };
        list = list.child(row);
    }
    list.into_any_element()
}

fn no_folder_view(cx: &mut App) -> AnyElement {
    let _ = cx;
    div()
        .px(px(20.))
        .py(px(10.))
        .flex()
        .flex_col()
        .gap(px(12.))
        .child(
            div()
                .line_height(relative(1.4))
                .child("You have not yet opened a folder."),
        )
        .child(
            parts::primary_button("explorer-open-folder", "Open Folder").on_click(
                |_, window, cx| commands::execute("workbench.action.files.openFolder", window, cx),
            ),
        )
        .into_any_element()
}

pub fn activate(cx: &mut App) {
    contributions::register_view_container(
        cx,
        ViewContainer {
            id: "explorer",
            title: "Explorer",
            icon: icons::FILES,
            location: Location::Sidebar,
            order: 0,
        },
    );
    contributions::register_view(
        cx,
        View::new(
            "workbench.explorer.openEditorsView",
            "explorer",
            "Open Editors",
            |_, cx| open_editors_view(cx),
        )
        .order(0)
        .collapsed(),
    );
    contributions::register_view(
        cx,
        View::new(
            "workbench.explorer.emptyView",
            "explorer",
            "No Folder Opened",
            |_, cx| no_folder_view(cx),
        )
        .order(1)
        .when(|cx| files::folder(cx).is_none()),
    );
    contributions::register_view(
        cx,
        View::new(
            "workbench.explorer.fileView",
            "explorer",
            "Folder",
            |_, cx| tree(cx).into_any_element(),
        )
        .order(1)
        .when(|cx| files::folder(cx).is_some())
        .dynamic_name(|cx| files::workspace_name(cx).unwrap_or_default())
        .action("explorer.newFile", icons::NEW_FILE, "New File...")
        .action("explorer.newFolder", icons::NEW_FOLDER, "New Folder...")
        .action(
            "workbench.files.action.refreshFilesExplorer",
            icons::REFRESH,
            "Refresh Explorer",
        )
        .action(
            "workbench.files.action.collapseExplorerFolders",
            icons::COLLAPSE_ALL,
            "Collapse Folders in Explorer",
        ),
    );

    let has_folder = |cx: &App| files::folder(cx).is_some();
    commands::register(
        cx,
        Command::new(
            "workbench.files.action.refreshFilesExplorer",
            "Refresh Explorer",
            |_, cx| refresh(cx),
        )
        .category("File")
        .enabled(has_folder),
    );
    commands::register(
        cx,
        Command::new(
            "workbench.files.action.collapseExplorerFolders",
            "Collapse Folders in Explorer",
            |_, cx| {
                tree(cx).update(cx, |t, cx| {
                    t.expanded.clear();
                    cx.notify();
                })
            },
        )
        .category("File")
        .enabled(has_folder),
    );
    // New File / New Folder: next to the selected entry (in its folder), named by a prompt in the quick input.
    for (id, title, is_dir) in [
        ("explorer.newFile", "New File...", false),
        ("explorer.newFolder", "New Folder...", true),
    ] {
        commands::register(
            cx,
            Command::new(id, title, move |window, cx| new_entry(is_dir, window, cx))
                .category("File")
                .enabled(has_folder),
        );
    }
    keybindings::register(cx, "ctrl+shift+e", "workbench.view.explorer");
}

/// The folder a new entry goes into: the selected folder, the selected file's folder, or the root.
fn target_folder(cx: &mut App) -> Option<PathBuf> {
    let t = tree(cx);
    let t = t.read(cx);
    let root = t.root.clone()?;
    Some(match &t.selected {
        Some(p) if p.is_dir() => p.clone(),
        Some(p) => p.parent().map(Path::to_path_buf).unwrap_or(root),
        None => root,
    })
}

fn new_entry(is_dir: bool, window: &mut Window, cx: &mut App) {
    let Some(dir) = target_folder(cx) else { return };
    crate::workbench::quick_input::prompt(
        if is_dir { "Folder name" } else { "File name" },
        move |name, window, cx| {
            let name = name.trim();
            if name.is_empty() {
                return;
            }
            let path = dir.join(name);
            let result = if is_dir {
                std::fs::create_dir_all(&path)
            } else {
                path.parent()
                    .map(std::fs::create_dir_all)
                    .transpose()
                    .and_then(|_| std::fs::write(&path, b""))
            };
            match result {
                Ok(()) => {
                    tree(cx).update(cx, |t, cx| {
                        t.expanded.insert(dir.clone());
                        t.children.clear();
                        t.selected = Some(path.clone());
                        cx.notify();
                    });
                    if !is_dir {
                        files::open_file(&path, true, window, cx);
                    }
                }
                Err(e) => crate::platform::output::log(
                    cx,
                    format!("[error] Could not create '{}': {e}", path.display()),
                ),
            }
        },
        window,
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn shows_what_is_added_to_a_folder_elsewhere(cx: &mut gpui_kit::TestAppContext) {
        let dir = std::env::temp_dir().join(format!("cds-explorer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.txt"), "").unwrap();
        let tree = cx.update(tree);
        let names = |cx: &mut gpui_kit::TestAppContext| {
            tree.update(cx, |t, _| {
                let rows = t.rows().into_iter();
                rows.map(|r| r.2.to_string()).collect::<Vec<_>>()
            })
        };
        cx.update(|cx| set_root(Some(dir.clone()), cx));
        assert_eq!(names(cx), ["a.txt"]);
        // A folder's time is only as fine as the disk's clock.
        std::thread::sleep(Duration::from_millis(30));
        std::fs::write(dir.join("b.txt"), "").unwrap();
        assert_eq!(names(cx), ["a.txt"]);
        cx.executor().advance_clock(LOOK);
        cx.run_until_parked();
        assert_eq!(names(cx), ["a.txt", "b.txt"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
