//! The editor service (`web/src/workbench/editorService.ts`): editors open as tabs in editor groups side by side;
//! opening an input that is open focuses its tab; Split Editor shows the active editor in a new group to the
//! right (the same editor, so edits show in both); closing a dirty editor asks to save first, unless another
//! group still shows it; a group whose last editor closes goes away, as VS Code's do.

use gpui_kit::{App, PromptLevel, SharedString, Window};

use super::{Workbench, read, update};
use crate::platform::contributions::{self, EditorInput, EditorInstance};

pub struct OpenEditor {
    pub input: EditorInput,
    pub instance: EditorInstance,
    /// A preview tab (italic) is replaced by the next preview; editing or double-clicking keeps it.
    pub pinned: bool,
}

impl OpenEditor {
    pub fn is_dirty(&self, cx: &App) -> bool {
        self.instance.is_dirty.as_ref().is_some_and(|d| d(cx))
    }
}

pub struct EditorGroup<E = OpenEditor> {
    pub editors: Vec<E>,
    pub active: Option<usize>,
    /// Its share of the editor area's width (the sash between groups moves it); new groups get 1.
    pub size: f32,
}

impl<E> Default for EditorGroup<E> {
    fn default() -> Self {
        Self {
            editors: Vec::new(),
            active: None,
            size: 1.,
        }
    }
}

impl<E> EditorGroup<E> {
    pub fn active_editor(&self) -> Option<&E> {
        self.active.and_then(|ix| self.editors.get(ix))
    }
}

impl Workbench {
    pub fn group(&self) -> &EditorGroup {
        &self.groups[self.active_group]
    }

    /// The active group's active editor.
    pub fn active_editor(&self) -> Option<&OpenEditor> {
        self.group().active_editor()
    }

    pub fn all_editors(&self) -> impl Iterator<Item = &OpenEditor> {
        self.groups.iter().flat_map(|g| g.editors.iter())
    }

    pub fn all_editors_mut(&mut self) -> impl Iterator<Item = &mut OpenEditor> {
        self.groups.iter_mut().flat_map(|g| g.editors.iter_mut())
    }
}

fn same(a: &EditorInput, b: &EditorInput) -> bool {
    a.type_id == b.type_id && a.resource == b.resource
}

/// Opens `input` in a tab of the active group (or focuses its open tab there). A preview (`pinned: false`) takes
/// the place of the group's preview tab, as VS Code's single-click in the Explorer does.
pub fn open_editor(input: EditorInput, pinned: bool, window: &mut Window, cx: &mut App) {
    let existing = read(cx, |wb, _| {
        wb.group()
            .editors
            .iter()
            .position(|e| same(&e.input, &input))
    })
    .flatten();
    if let Some(ix) = existing {
        update(cx, |wb, cx| {
            let g = wb.active_group;
            wb.groups[g].active = Some(ix);
            if pinned {
                wb.groups[g].editors[ix].pinned = true;
            }
            cx.notify();
        });
        focus_active(window, cx);
        update_title(window, cx);
        return;
    }
    // The same input open in another group shares that editor (one buffer, one dirty state), as a split does.
    let shared = read(cx, |wb, _| {
        wb.all_editors()
            .find(|e| same(&e.input, &input))
            .map(|e| e.instance.clone())
    })
    .flatten();
    let instance = match shared {
        Some(instance) => instance,
        None => {
            let Some(create) = contributions::editor_type(cx, input.type_id) else {
                crate::platform::output::log(
                    cx,
                    format!("[warning] no editor for '{}'", input.type_id),
                );
                return;
            };
            create(&input, window, cx)
        }
    };
    update(cx, |wb, cx| {
        let group = &mut wb.groups[wb.active_group];
        let preview = if pinned {
            None
        } else {
            group.editors.iter().position(|e| !e.pinned)
        };
        let editor = OpenEditor {
            input,
            instance,
            pinned,
        };
        let ix = match preview {
            Some(ix) => {
                group.editors[ix] = editor;
                ix
            }
            None => {
                let at = group.active.map(|a| a + 1).unwrap_or(group.editors.len());
                group.editors.insert(at, editor);
                at
            }
        };
        group.active = Some(ix);
        cx.notify();
    });
    focus_active(window, cx);
    update_title(window, cx);
}

/// Opens `input` beside the active group (VS Code's "to the side"): in the group to its right, made when there is
/// none.
pub fn open_to_side(input: EditorInput, window: &mut Window, cx: &mut App) {
    update(cx, |wb, cx| {
        let at = wb.active_group + 1;
        if at >= wb.groups.len() {
            wb.groups.push(EditorGroup::default());
        }
        wb.active_group = at;
        cx.notify();
    });
    open_editor(input, true, window, cx);
}

/// Split Editor (Ctrl+\): the active editor, also in a new group to the right of the active one.
pub fn split_editor(window: &mut Window, cx: &mut App) {
    update(cx, |wb, cx| {
        let Some(e) = wb.active_editor() else { return };
        let copy = OpenEditor {
            input: e.input.clone(),
            instance: e.instance.clone(),
            pinned: true,
        };
        // The new group takes half of the one split, as VS Code's.
        let half = wb.groups[wb.active_group].size / 2.;
        wb.groups[wb.active_group].size = half;
        let at = wb.active_group + 1;
        wb.groups.insert(
            at,
            EditorGroup {
                editors: vec![copy],
                active: Some(0),
                size: half,
            },
        );
        wb.active_group = at;
        cx.notify();
    });
    focus_active(window, cx);
}

pub fn focus_group(group: usize, window: &mut Window, cx: &mut App) {
    update(cx, |wb, cx| {
        if group < wb.groups.len() {
            wb.active_group = group;
            cx.notify();
        }
    });
    focus_active(window, cx);
    update_title(window, cx);
}

pub fn group_count(cx: &App) -> usize {
    read(cx, |wb, _| wb.groups.len()).unwrap_or(1)
}

/// Moves keyboard focus into the active editor (its text, for a text editor).
pub fn focus_active(window: &mut Window, cx: &mut App) {
    let focus = read(cx, |wb, _| {
        wb.active_editor().and_then(|e| e.instance.focus.clone())
    })
    .flatten();
    match focus {
        Some(focus) => window.defer(cx, move |window, cx| focus(window, cx)),
        // An editor that takes no keyboard (Welcome): the workbench keeps it, so its shortcuts still work.
        None => {
            if let Some(handle) = read(cx, |wb, _| wb.focus.clone()) {
                window.defer(cx, move |window, cx| handle.focus(window, cx));
            }
        }
    }
}

/// The window title follows the active editor ("main.c - Code Designer"), as VS Code's does.
pub fn update_title(window: &mut Window, cx: &mut App) {
    let title = read(cx, |wb, cx| {
        wb.active_editor().map(|e| {
            format!(
                "{}{} - Code Designer Studio",
                if e.is_dirty(cx) { "● " } else { "" },
                e.input.title
            )
        })
    })
    .flatten()
    .unwrap_or_else(|| "Code Designer Studio".into());
    window.set_window_title(&title);
}

pub fn has_active_editor(cx: &App) -> bool {
    read(cx, |wb, _| wb.active_editor().is_some()).unwrap_or(false)
}

/// Editors open in all groups.
pub fn editor_count(cx: &App) -> usize {
    read(cx, |wb, _| wb.all_editors().count()).unwrap_or(0)
}

/// The active group's editors (Next/Previous Editor cycle these).
pub fn group_editor_count(cx: &App) -> usize {
    read(cx, |wb, _| wb.group().editors.len()).unwrap_or(0)
}

/// Closes the tab at `ix` of `group`. A dirty editor asks Save / Don't Save / Cancel first, as VS Code does,
/// unless another group still shows it.
pub fn close_editor(group: usize, ix: usize, window: &mut Window, cx: &mut App) {
    let Some((title, dirty, save, elsewhere)) = read(cx, |wb, cx| {
        let e = wb.groups.get(group)?.editors.get(ix)?;
        let elsewhere = wb.groups.iter().enumerate().any(|(g, grp)| {
            grp.editors
                .iter()
                .enumerate()
                .any(|(i, o)| (g, i) != (group, ix) && same(&o.input, &e.input))
        });
        Some((
            e.input.title.clone(),
            e.is_dirty(cx),
            e.instance.save.clone(),
            elsewhere,
        ))
    })
    .flatten() else {
        return;
    };
    if !dirty || elsewhere {
        remove(group, ix, window, cx);
        return;
    }
    let answer = crate::platform::dialogs::prompt(
        window,
        cx,
        PromptLevel::Warning,
        &format!("Do you want to save the changes you made to {title}?"),
        Some("Your changes will be lost if you don't save them."),
        &["Save", "Don't Save", "Cancel"],
    );
    window
        .spawn(cx, async move |cx| {
            let Ok(choice) = answer.await else { return };
            let _ = cx.update(|window, cx| match choice {
                0 => {
                    if let Some(save) = save {
                        save(window, cx);
                    }
                    let still_dirty = read(cx, |wb, cx| {
                        wb.groups
                            .get(group)
                            .and_then(|g| g.editors.get(ix))
                            .is_some_and(|e| e.is_dirty(cx))
                    })
                    .unwrap_or(false);
                    if !still_dirty {
                        remove(group, ix, window, cx);
                    }
                }
                1 => remove(group, ix, window, cx),
                _ => {}
            });
        })
        .detach();
}

fn remove(group: usize, ix: usize, window: &mut Window, cx: &mut App) {
    update(cx, |wb, cx| {
        let Some(g) = wb.groups.get_mut(group) else {
            return;
        };
        if ix >= g.editors.len() {
            return;
        }
        g.editors.remove(ix);
        g.active = match g.active {
            _ if g.editors.is_empty() => None,
            Some(a) if a > ix => Some(a - 1),
            Some(a) if a == ix => Some(a.min(g.editors.len() - 1)),
            other => other,
        };
        // An emptied group goes away (while another remains), as VS Code's `closeEmptyGroups`.
        if g.editors.is_empty() && wb.groups.len() > 1 {
            // Its width goes to the group beside it, so the others keep theirs.
            let size = wb.groups.remove(group).size;
            let neighbour = group.min(wb.groups.len() - 1);
            wb.groups[neighbour].size += size;
            if wb.active_group >= group && wb.active_group > 0 {
                wb.active_group -= 1;
            }
        }
        cx.notify();
    });
    focus_active(window, cx);
    update_title(window, cx);
}

/// Moves the tab at `ix` of `from` to `to`, before the tab at `before` (at the end when `None`), as dragging a tab
/// does. When `to` already has the same input, that tab is kept and focused and the dragged one goes. A group left
/// empty goes away, as when its last tab closes.
pub fn move_editor(
    from: usize,
    ix: usize,
    to: usize,
    before: Option<usize>,
    window: &mut Window,
    cx: &mut App,
) {
    update(cx, |wb, cx| {
        let at = (from, ix, to, before);
        if moved(&mut wb.groups, &mut wb.active_group, at, |a, b| {
            same(&a.input, &b.input)
        }) {
            cx.notify();
        }
    });
    focus_active(window, cx);
    update_title(window, cx);
}

/// [`move_editor`] on the groups themselves. False when nothing moved.
fn moved<E>(
    groups: &mut Vec<EditorGroup<E>>,
    active_group: &mut usize,
    (from, ix, to, before): (usize, usize, usize, Option<usize>),
    same: impl Fn(&E, &E) -> bool,
) -> bool {
    if from >= groups.len() || to >= groups.len() || ix >= groups[from].editors.len() {
        return false;
    }
    if from == to {
        let g = &mut groups[from];
        let mut at = before.unwrap_or(g.editors.len()).min(g.editors.len());
        if at == ix || at == ix + 1 {
            g.active = Some(ix);
            *active_group = from;
            return true;
        }
        let editor = g.editors.remove(ix);
        if at > ix {
            at -= 1;
        }
        g.editors.insert(at, editor);
        g.active = Some(at);
        *active_group = from;
        return true;
    }
    let editor = groups[from].editors.remove(ix);
    let source = &mut groups[from];
    source.active = match source.active {
        _ if source.editors.is_empty() => None,
        Some(a) if a > ix => Some(a - 1),
        Some(a) if a == ix => Some(a.min(source.editors.len() - 1)),
        other => other,
    };
    let target = &mut groups[to];
    let at = match target.editors.iter().position(|e| same(e, &editor)) {
        Some(open) => open,
        None => {
            let at = before
                .unwrap_or(target.editors.len())
                .min(target.editors.len());
            target.editors.insert(at, editor);
            at
        }
    };
    target.active = Some(at);
    let mut to = to;
    if groups[from].editors.is_empty() && groups.len() > 1 {
        // Its width goes to the group that took its tab, so the others keep theirs.
        let size = groups.remove(from).size;
        if to > from {
            to -= 1;
        }
        groups[to].size += size;
    }
    *active_group = to;
    true
}

pub fn close_active_editor(window: &mut Window, cx: &mut App) {
    if let Some((g, ix)) = read(cx, |wb, _| {
        wb.group().active.map(|ix| (wb.active_group, ix))
    })
    .flatten()
    {
        close_editor(g, ix, window, cx);
    }
}

/// Closes the active group's editors (and so the group, when another remains).
pub fn close_group(window: &mut Window, cx: &mut App) {
    let (g, count) =
        read(cx, |wb, _| (wb.active_group, wb.group().editors.len())).unwrap_or((0, 0));
    for ix in (0..count).rev() {
        close_editor(g, ix, window, cx);
    }
}

/// Closes every editor in every group (right to left, so indexes hold while dirty ones ask).
pub fn close_all_editors(window: &mut Window, cx: &mut App) {
    let counts: Vec<usize> = read(cx, |wb, _| {
        wb.groups.iter().map(|g| g.editors.len()).collect()
    })
    .unwrap_or_default();
    for (g, count) in counts.into_iter().enumerate().rev() {
        for ix in (0..count).rev() {
            close_editor(g, ix, window, cx);
        }
    }
}

pub fn cycle_editor(delta: isize, window: &mut Window, cx: &mut App) {
    update(cx, |wb: &mut Workbench, cx| {
        let g = &mut wb.groups[wb.active_group];
        let n = g.editors.len() as isize;
        if n == 0 {
            return;
        }
        let cur = g.active.unwrap_or(0) as isize;
        g.active = Some((cur + delta).rem_euclid(n) as usize);
        cx.notify();
    });
    focus_active(window, cx);
    update_title(window, cx);
}

pub fn activate(group: usize, ix: usize, window: &mut Window, cx: &mut App) {
    update(cx, |wb, cx| {
        if let Some(g) = wb.groups.get_mut(group)
            && ix < g.editors.len()
        {
            g.active = Some(ix);
            wb.active_group = group;
            cx.notify();
        }
    });
    focus_active(window, cx);
    update_title(window, cx);
}

pub fn pin(group: usize, ix: usize, cx: &mut App) {
    update(cx, |wb, cx| {
        if let Some(e) = wb.groups.get_mut(group).and_then(|g| g.editors.get_mut(ix)) {
            e.pinned = true;
            cx.notify();
        }
    });
}

/// Replaces an open tab's input in every group (Save As renames an untitled file), keeping its editor.
pub fn retarget(old_resource: &SharedString, input: EditorInput, cx: &mut App) {
    update(cx, |wb, cx| {
        for e in wb
            .all_editors_mut()
            .filter(|e| &e.input.resource == old_resource)
        {
            e.input = input.clone();
        }
        cx.notify();
    });
}

/// Saves the active editor (Ctrl+S).
pub fn save_active(window: &mut Window, cx: &mut App) {
    let save = read(cx, |wb, _| {
        wb.active_editor().and_then(|e| e.instance.save.clone())
    })
    .flatten();
    if let Some(save) = save {
        save(window, cx);
    }
}

pub fn any_dirty(cx: &App) -> bool {
    read(cx, |wb, cx| wb.all_editors().any(|e| e.is_dirty(cx))).unwrap_or(false)
}

/// Saves each dirty editor once (a split shows one editor in two groups).
pub fn save_all(window: &mut Window, cx: &mut App) {
    let saves: Vec<_> = read(cx, |wb, cx| {
        let mut seen = Vec::new();
        wb.all_editors()
            .filter(|e| e.is_dirty(cx))
            .filter(|e| {
                let key = (e.input.type_id, e.input.resource.clone());
                let new = !seen.contains(&key);
                seen.push(key);
                new
            })
            .filter_map(|e| e.instance.save.clone())
            .collect()
    })
    .unwrap_or_default();
    for save in saves {
        save(window, cx);
    }
}

/// Is the active editor's input this one (the Explorer highlights the active file).
pub fn is_active_resource(cx: &App, resource: &str) -> bool {
    read(cx, |wb, _| {
        wb.active_editor()
            .is_some_and(|e| e.input.resource == resource)
    })
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn groups(tabs: &[&[&'static str]]) -> Vec<EditorGroup<&'static str>> {
        tabs.iter()
            .map(|t| EditorGroup {
                editors: t.to_vec(),
                active: Some(0),
                size: 1.,
            })
            .collect()
    }

    fn tabs(groups: &[EditorGroup<&'static str>]) -> Vec<Vec<&'static str>> {
        groups.iter().map(|g| g.editors.clone()).collect()
    }

    #[test]
    fn a_tab_dragged_to_another_group_moves_there() {
        let mut g = groups(&[&["game", "controller"], &["disassembly"]]);
        let mut active = 0;
        assert!(moved(&mut g, &mut active, (0, 1, 1, None), |a, b| a == b));
        assert_eq!(tabs(&g), [vec!["game"], vec!["disassembly", "controller"]]);
        assert_eq!((active, g[1].active), (1, Some(1)));
        assert!(moved(&mut g, &mut active, (1, 1, 1, Some(0)), |a, b| a == b));
        assert_eq!(tabs(&g), [vec!["game"], vec!["controller", "disassembly"]]);
    }

    #[test]
    fn a_group_emptied_by_a_drag_goes_and_gives_its_width_away() {
        let mut g = groups(&[&["game"], &["controller"]]);
        g[0].size = 0.7;
        g[1].size = 0.3;
        let mut active = 0;
        assert!(moved(&mut g, &mut active, (0, 0, 1, Some(0)), |a, b| a == b));
        assert_eq!(tabs(&g), [vec!["game", "controller"]]);
        assert_eq!(active, 0);
        assert!((g[0].size - 1.).abs() < 1e-6);
    }

    #[test]
    fn a_tab_already_open_in_the_target_is_focused_there() {
        let mut g = groups(&[&["game", "memory"], &["memory", "regs"]]);
        g[1].active = Some(1);
        let mut active = 0;
        assert!(moved(&mut g, &mut active, (0, 1, 1, None), |a, b| a == b));
        assert_eq!(tabs(&g), [vec!["game"], vec!["memory", "regs"]]);
        assert_eq!((active, g[1].active), (1, Some(0)));
    }
}
