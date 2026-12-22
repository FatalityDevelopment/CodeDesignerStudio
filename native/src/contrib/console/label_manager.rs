//! The Label Manager, as Code Designer's (`labelManager.tsx`): the game's label sets, their labels as a tree
//! (members under the pointers and structs they belong to), each with its live value, and a form to add and edit
//! them. Members are found through the game's pointers, so the tree shows a structure as it is in the running game.

use std::{
    collections::{HashMap, HashSet},
    time::Duration,
};

use gpui_kit::{
    AnyElement, App, AppContext, ClickEvent, Context, Entity, FocusHandle, Focusable,
    InteractiveElement, IntoElement, KeyDownEvent, ParentElement, PathPromptOptions, PromptLevel,
    Render, Rgba, SharedString, StatefulInteractiveElement, Styled, Subscription, Task, Window,
    component::{
        Sizable,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgba,
};

use super::{
    ai_labels::code_space,
    cdp,
    disassembly::{self, c, panel_border, tool, tool_button, toolbar_bg, widget_bg},
    label_sets::{
        self, DEFAULT_SET, IOP_SPACE, LABEL_TYPES, LabelEntry, LabelSetData, VALUE_TYPES,
        child_address, hex_address, parse_number, parse_path,
    },
    target,
};
use crate::{
    base::icons::{self, icon},
    platform::output,
    theme,
    workbench::{parts, quick_input},
};

pub const LABEL_MANAGER: &str = "console.labelManager";

/// An address to open the form on (Add to Label Manager), with a serial so asking twice opens it twice.
#[derive(Default)]
struct Request(Option<(u64, u64)>);
impl gpui_kit::Global for Request {}

/// Opens the Label Manager, with the form open on `address` when given (Add to Label Manager).
pub fn show(address: Option<u64>, window: &mut Window, cx: &mut App) {
    if let Some(address) = address {
        let r = cx.default_global::<Request>();
        let serial = r.0.map(|x| x.1 + 1).unwrap_or(1);
        r.0 = Some((address, serial));
    }
    crate::platform::commands::execute("console.openLabelManager", window, cx);
}

/// Code Designer's type badges, and their colours (`.lm-badge-*`).
fn badge(kind: &str) -> (&'static str, Rgba, Rgba) {
    match kind {
        "Function" => ("FNC", c(0x3a3d1e), c(0xdcdcaa)),
        "Struct" => ("Struct", c(0x1e3a4a), c(0x4fc1ff)),
        "Array" => ("Array", c(0x1e3a4a), c(0x4fc1ff)),
        "ArrayOfPointers" => ("Ptr[]", c(0x1e3a4a), c(0x4fc1ff)),
        "LinkedList" => ("List", c(0x1e3a4a), c(0x4fc1ff)),
        "Pointer" => ("Ptr", c(0x1e3a4a), c(0x4fc1ff)),
        "String" => ("Str", c(0x4a2e1e), c(0xce9178)),
        "Float" => ("Float", c(0x2e3a1e), c(0xb5cea8)),
        "Value" => ("Value", c(0x2e3a1e), c(0xb5cea8)),
        _ => ("Addr", rgba(0xffffff14), c(0xd4d4d4)),
    }
}

/// A live value's colour (`.lm-live-*`).
fn live_colour(kind: &str) -> Rgba {
    match kind {
        "String" => c(0xce9178),
        "Pointer" | "Address" => c(0xc586c0),
        _ => c(0xb5cea8),
    }
}

const PAGE_SIZES: [usize; 4] = [50, 100, 250, 500];
/// Live values are read again this often while Live is on.
const LIVE: Duration = Duration::from_millis(500);

#[derive(Clone, Copy, PartialEq)]
enum Column {
    Type,
    Address,
    Name,
    Comment,
}

#[derive(Clone)]
struct Row {
    entry: LabelEntry,
    depth: usize,
    children: usize,
}

/// The set's entries as a tree in display order: roots sorted, each followed by its members (when expanded).
fn tree_rows(
    set: &LabelSetData,
    sort: Column,
    descending: bool,
    expanded: &HashSet<String>,
    keep: &dyn Fn(&LabelEntry) -> bool,
) -> Vec<Row> {
    let mut children: HashMap<&str, Vec<&LabelEntry>> = HashMap::new();
    for e in &set.entries {
        if let Some(p) = &e.parent_address {
            children.entry(p.as_str()).or_default().push(e);
        }
    }
    let key = |e: &LabelEntry| -> String {
        match sort {
            Column::Type => e.type_name().to_owned(),
            Column::Name => e.name.to_lowercase(),
            Column::Comment => e.comment.clone().unwrap_or_default().to_lowercase(),
            Column::Address => e.address.clone(),
        }
    };
    let mut roots: Vec<&LabelEntry> = set
        .entries
        .iter()
        .filter(|e| e.parent_address.is_none() && keep(e))
        .collect();
    roots.sort_by(|a, b| {
        let o = key(a).cmp(&key(b));
        if descending { o.reverse() } else { o }
    });
    fn walk(
        e: &LabelEntry,
        depth: usize,
        children: &HashMap<&str, Vec<&LabelEntry>>,
        expanded: &HashSet<String>,
        rows: &mut Vec<Row>,
    ) {
        let mut kids = children
            .get(e.address.as_str())
            .cloned()
            .unwrap_or_default();
        kids.sort_by_key(|k| k.offset.unwrap_or(0));
        rows.push(Row {
            entry: e.clone(),
            depth,
            children: kids.len(),
        });
        if expanded.contains(&e.address) && depth < 16 {
            for k in kids {
                walk(k, depth + 1, children, expanded, rows);
            }
        }
    }
    let mut rows = Vec::new();
    for r in roots {
        walk(r, 0, &children, expanded, &mut rows);
    }
    rows
}

/// The editing form: what is not typed (type, value type, flags) and where it was opened.
struct Form {
    original: Option<String>,
    parent: Option<String>,
    kind: String,
    value_type: String,
    dynamic: bool,
    hidden: bool,
}

/// The form's text fields.
struct Fields {
    address: Entity<InputState>,
    offset: Entity<InputState>,
    name: Entity<InputState>,
    comment: Entity<InputState>,
    args: Entity<InputState>,
    rets: Entity<InputState>,
    stride: Entity<InputState>,
    count: Entity<InputState>,
    next: Entity<InputState>,
    node_size: Entity<InputState>,
}

impl Fields {
    fn all(&self) -> [&Entity<InputState>; 10] {
        [
            &self.address,
            &self.offset,
            &self.name,
            &self.comment,
            &self.args,
            &self.rets,
            &self.stride,
            &self.count,
            &self.next,
            &self.node_size,
        ]
    }
}

pub struct LabelManager {
    focus: FocusHandle,
    filter: Entity<InputState>,
    type_filter: Option<&'static str>,
    sort: (Column, bool),
    page: usize,
    page_size: usize,
    expanded: HashSet<String>,
    live: bool,
    values: HashMap<String, String>,
    /// Where each member resolves now (None: a pointer on its path is null).
    where_: HashMap<String, Option<u64>>,
    /// What the values were read for (rows, pauses, set changes), so they are read again when that changes.
    values_key: Option<(String, u64, u64)>,
    reads: u64,
    form: Option<Form>,
    fields: Fields,
    problem: Option<String>,
    seen_request: u64,
    _live: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl LabelManager {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = |placeholder: &str, window: &mut Window, cx: &mut Context<Self>| {
            let placeholder = placeholder.to_owned();
            cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
        };
        let filter = input("Filter by address, name or comment…", window, cx);
        let fields = Fields {
            address: input("0x001C8A00", window, cx),
            offset: input("0x0010", window, cx),
            name: input("PlayerHealth", window, cx),
            comment: input("What it is, and the evidence", window, cx),
            args: input("a0=playerPtr, a1=flags", window, cx),
            rets: input("v0=result", window, cx),
            stride: input("bytes between elements", window, cx),
            count: input("elements (empty: unknown)", window, cx),
            next: input("offset of the next-node pointer", window, cx),
            node_size: input("bytes", window, cx),
        };
        let mut subscriptions =
            vec![
                cx.subscribe_in(&filter, window, |this, _, event: &InputEvent, _, cx| {
                    if let InputEvent::Change = event {
                        this.page = 0;
                        cx.notify();
                    }
                }),
            ];
        for field in fields.all() {
            subscriptions.push(cx.subscribe_in(
                field,
                window,
                |this, _, event: &InputEvent, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        this.save(window, cx);
                    }
                },
            ));
        }
        Self {
            focus: cx.focus_handle(),
            filter,
            type_filter: None,
            sort: (Column::Address, false),
            page: 0,
            page_size: 100,
            expanded: HashSet::new(),
            live: false,
            values: HashMap::new(),
            where_: HashMap::new(),
            values_key: None,
            reads: 0,
            form: None,
            fields,
            problem: None,
            seen_request: 0,
            _live: None,
            _subscriptions: subscriptions,
        }
    }

    fn set(cx: &App) -> Option<LabelSetData> {
        label_sets::active_set(cx).cloned()
    }

    fn open_form(
        &mut self,
        form: Form,
        entry: Option<&LabelEntry>,
        address: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let num = |v: Option<u64>| v.map(|v| v.to_string()).unwrap_or_default();
        let e = entry.cloned().unwrap_or_default();
        let values = [
            (
                &self.fields.address,
                if e.parent_address.is_some() {
                    String::new()
                } else if entry.is_some() {
                    e.address.clone()
                } else {
                    address.to_owned()
                },
            ),
            (
                &self.fields.offset,
                e.offset.map(|o| format!("0x{o:X}")).unwrap_or_else(|| {
                    if form.parent.is_some() {
                        "0x0".into()
                    } else {
                        String::new()
                    }
                }),
            ),
            (&self.fields.name, e.name.clone()),
            (&self.fields.comment, e.comment.clone().unwrap_or_default()),
            (&self.fields.args, e.arg_regs.join(", ")),
            (&self.fields.rets, e.return_regs.join(", ")),
            (&self.fields.stride, num(e.element_stride)),
            (&self.fields.count, num(e.element_count)),
            (&self.fields.next, num(e.node_next_offset)),
            (&self.fields.node_size, num(e.node_size)),
        ];
        for (state, value) in values {
            state.update(cx, |s, cx| s.set_value(value, window, cx));
        }
        let first = if form.parent.is_some() || form.original.is_some() {
            &self.fields.name
        } else {
            &self.fields.address
        };
        first.update(cx, |s, cx| s.focus(window, cx));
        self.form = Some(form);
        self.problem = None;
        cx.notify();
    }

    fn add(&mut self, address: Option<u64>, window: &mut Window, cx: &mut Context<Self>) {
        let form = Form {
            original: None,
            parent: None,
            kind: "Address".into(),
            value_type: String::new(),
            dynamic: false,
            hidden: false,
        };
        self.open_form(
            form,
            None,
            &address.map(hex_address).unwrap_or_default(),
            window,
            cx,
        );
    }

    fn add_member(&mut self, parent: &str, window: &mut Window, cx: &mut Context<Self>) {
        let form = Form {
            original: None,
            parent: Some(parent.to_owned()),
            kind: "Address".into(),
            value_type: String::new(),
            dynamic: false,
            hidden: false,
        };
        self.open_form(form, None, "", window, cx);
    }

    fn edit(&mut self, e: &LabelEntry, window: &mut Window, cx: &mut Context<Self>) {
        let form = Form {
            original: Some(e.address.clone()),
            parent: e.parent_address.clone(),
            kind: e.type_name().to_owned(),
            value_type: e.value_type.clone().unwrap_or_default(),
            dynamic: e.dynamic,
            hidden: e.hidden,
        };
        self.open_form(form, Some(e), "", window, cx);
    }

    /// The entry the form describes, or what is wrong with it.
    fn entry_of(&self, cx: &App) -> Result<LabelEntry, String> {
        let form = self.form.as_ref().ok_or("No label is being edited.")?;
        let text = |s: &Entity<InputState>| s.read(cx).value().trim().to_string();
        let name = text(&self.fields.name);
        if name.is_empty() {
            return Err("A label needs a name.".into());
        }
        let (address, offset) = match &form.parent {
            Some(parent) => {
                let offset = parse_number(&text(&self.fields.offset))
                    .ok_or("The offset is a number (hex with 0x, or decimal).")?;
                (child_address(parent, offset), Some(offset))
            }
            None => {
                let at = parse_number(&text(&self.fields.address))
                    .filter(|a| *a <= 0xffff_ffff)
                    .ok_or("The address is a hex number, like 0x001C8A00.")?;
                (hex_address(at), None)
            }
        };
        let list = |s: &Entity<InputState>| -> Vec<String> {
            text(s)
                .split(',')
                .map(|x| x.trim().to_owned())
                .filter(|x| !x.is_empty())
                .collect()
        };
        let kind = form.kind.as_str();
        let comment = text(&self.fields.comment);
        Ok(LabelEntry {
            address,
            parent_address: form.parent.clone(),
            offset,
            name,
            comment: (!comment.is_empty()).then_some(comment),
            value_type: (!form.value_type.is_empty()).then(|| form.value_type.clone()),
            hidden: form.hidden,
            dynamic: form.dynamic,
            kind: (kind != "Address").then(|| kind.to_owned()),
            arg_regs: if kind == "Function" {
                list(&self.fields.args)
            } else {
                Vec::new()
            },
            return_regs: if kind == "Function" {
                list(&self.fields.rets)
            } else {
                Vec::new()
            },
            element_stride: (kind == "Array")
                .then(|| parse_number(&text(&self.fields.stride)))
                .flatten(),
            element_count: (kind == "Array")
                .then(|| parse_number(&text(&self.fields.count)))
                .flatten(),
            node_next_offset: (kind == "LinkedList")
                .then(|| parse_number(&text(&self.fields.next)))
                .flatten(),
            node_size: (kind == "LinkedList")
                .then(|| parse_number(&text(&self.fields.node_size)))
                .flatten(),
        })
    }

    fn save(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        let Some(form) = &self.form else { return };
        let space = code_space(cx);
        let set_name = Self::set(cx)
            .map(|s| s.set_name)
            .unwrap_or_else(|| label_sets::default_set(&space));
        match self.entry_of(cx) {
            Err(problem) => self.problem = Some(problem),
            Ok(entry) => {
                if let Some(original) = form.original.clone().filter(|o| *o != entry.address) {
                    label_sets::delete_entry(cx, &set_name, &original);
                }
                if let Some(parent) = &entry.parent_address {
                    self.expanded.insert(parent.clone());
                }
                label_sets::put_entry_in(cx, &set_name, Some(&space), entry);
                self.form = None;
                self.problem = None;
            }
        }
        cx.notify();
    }

    fn remove(&mut self, e: &LabelEntry, window: &mut Window, cx: &mut Context<Self>) {
        let Some(set) = Self::set(cx) else { return };
        let below = format!("{}:", e.address);
        let members = set
            .entries
            .iter()
            .filter(|x| x.address.starts_with(&below))
            .count();
        let (set_name, address) = (set.set_name.clone(), e.address.clone());
        if members == 0 {
            label_sets::delete_entry(cx, &set_name, &address);
            return;
        }
        let answer = crate::platform::dialogs::prompt(
            window,
            cx,
            PromptLevel::Warning,
            &format!(
                "Delete {} and its {members} member{}?",
                e.name,
                if members == 1 { "" } else { "s" }
            ),
            None,
            &["Delete", "Cancel"],
        );
        cx.spawn(async move |_, cx| {
            if answer.await == Ok(0) {
                cx.update(|cx| label_sets::delete_entry(cx, &set_name, &address));
            }
        })
        .detach();
    }

    fn go_to(&self, e: &LabelEntry, window: &mut Window, cx: &mut App) {
        let at = if e.parent_address.is_some() {
            self.where_.get(&e.address).copied().flatten()
        } else {
            parse_path(&e.address).map(|p| p.0)
        };
        let Some(at) = at else {
            output::log(
                cx,
                format!(
                    "{} has no address now: a pointer on its path is null.",
                    e.name
                ),
            );
            return;
        };
        let space = Self::set(cx)
            .map(|s| s.space().to_owned())
            .unwrap_or_default();
        // The processor that runs from the set's space.
        let cpu = target::description(cx).and_then(|d| {
            let cpu = d.cpus.iter().find(|c| c.code_space == space);
            cpu.or(d.cpus.first()).map(|c| c.id.clone())
        });
        if let Some(cpu) = cpu {
            disassembly::show(&cpu, at, window, cx);
        }
    }

    /// Reads the live values of the rows shown (and where their members are now).
    fn read_values(&mut self, rows: &[Row], space: String, cx: &mut Context<Self>) {
        let Some(cdp) = target::connection(cx).filter(|_| target::is_connected(cx)) else {
            self.values.clear();
            return;
        };
        self.reads += 1;
        let mine = self.reads;
        let entries: Vec<LabelEntry> = rows.iter().map(|r| r.entry.clone()).collect();
        let task = cdp::run(async move {
            let members: Vec<String> = entries
                .iter()
                .filter(|e| e.parent_address.is_some())
                .map(|e| e.address.clone())
                .collect();
            let resolved = if members.is_empty() {
                HashMap::new()
            } else {
                label_sets::resolve_paths(&cdp, &space, &members).await?
            };
            let at = |e: &LabelEntry| {
                if e.parent_address.is_some() {
                    resolved.get(&e.address).copied().flatten()
                } else {
                    parse_path(&e.address).map(|p| p.0)
                }
            };
            let readable: Vec<(LabelEntry, u64)> = entries
                .iter()
                .filter(|e| e.type_name() != "Function")
                .filter_map(|e| Some((e.clone(), at(e)?)))
                .collect();
            let values = label_sets::read_live_values(&cdp, &space, &readable).await?;
            let where_: HashMap<String, Option<u64>> =
                entries.iter().map(|e| (e.address.clone(), at(e))).collect();
            Ok::<_, String>((values, where_))
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok((values, where_))) = task.await else {
                return;
            };
            let _ = this.update(cx, |this, cx| {
                if this.reads == mine {
                    this.values = values;
                    this.where_ = where_;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn set_live(&mut self, live: bool, cx: &mut Context<Self>) {
        self.live = live;
        self._live = live.then(|| {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor().timer(LIVE).await;
                    if this
                        .update(cx, |this, cx| {
                            this.values_key = None;
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
        });
        cx.notify();
    }

    fn new_set(window: &mut Window, cx: &mut App) {
        quick_input::prompt(
            "New label set: its name (socom2-structs, ai-analysis…)",
            |name, _, cx| {
                let space = code_space(cx);
                if !name.trim().is_empty()
                    && let Err(e) = label_sets::create_set_in(cx, name.trim(), Some(&space))
                {
                    output::log(cx, e);
                }
            },
            window,
            cx,
        );
    }

    fn rename_set(set: &LabelSetData, window: &mut Window, cx: &mut App) {
        let from = set.set_name.clone();
        quick_input::prompt_with(
            format!("Rename {from}"),
            from.clone(),
            move |name, _, cx| {
                let name = name.trim();
                if !name.is_empty()
                    && name != from
                    && let Err(e) = label_sets::rename_set(cx, &from, name)
                {
                    output::log(cx, e);
                }
            },
            window,
            cx,
        );
    }

    fn delete_set(set: &LabelSetData, window: &mut Window, cx: &mut App) {
        let name = set.set_name.clone();
        let answer = crate::platform::dialogs::prompt(
            window,
            cx,
            PromptLevel::Warning,
            &format!("Delete the label set {name}?"),
            Some(&format!("Its {} labels are deleted.", set.entries.len())),
            &["Delete", "Cancel"],
        );
        cx.spawn(async move |cx| {
            if answer.await == Ok(0) {
                cx.update(|cx| label_sets::delete_set(cx, &name));
            }
        })
        .detach();
    }

    fn import(window: &mut Window, cx: &mut App) {
        let answer = crate::platform::dialogs::prompt_for_paths(
            cx,
            PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Import".into()),
            },
        );
        window
            .spawn(cx, async move |cx| {
                let Ok(Ok(Some(paths))) = answer.await else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let _ = cx.update(|_, cx| {
                    let fallback = path
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let result = std::fs::read_to_string(&path)
                        .map_err(|e| e.to_string())
                        .and_then(|text| label_sets::import_set(cx, &text, &fallback));
                    match result {
                        Ok(name) => {
                            label_sets::choose_set(cx, &name);
                            output::log(cx, format!("Imported the label set {name}."));
                        }
                        Err(e) => output::log(cx, format!("That file is not a label set: {e}")),
                    }
                });
            })
            .detach();
    }

    fn export(set: &LabelSetData, window: &mut Window, cx: &mut App) {
        let dir = std::env::var_os("USERPROFILE")
            .map(std::path::PathBuf::from)
            .unwrap_or_default();
        let answer = crate::platform::dialogs::prompt_for_new_path(
            cx,
            &dir,
            Some(&format!("{}.json", set.set_name)),
        );
        let text = label_sets::serialize_label_set(set);
        window
            .spawn(cx, async move |cx| {
                let Ok(Ok(Some(path))) = answer.await else {
                    return;
                };
                let _ = cx.update(|_, cx| match std::fs::write(&path, text) {
                    Ok(()) => output::log(cx, format!("Exported to {}", path.display())),
                    Err(e) => output::log(cx, format!("The set could not be written: {e}")),
                });
            })
            .detach();
    }

    fn on_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" && self.form.is_some() {
            self.form = None;
            self.problem = None;
            cx.stop_propagation();
            cx.notify();
        }
    }
}

impl Focusable for LabelManager {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn cell(width: Option<f32>) -> gpui_kit::Div {
    let d = div()
        .px(px(8.))
        .py(px(2.))
        .flex()
        .items_center()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap();
    match width {
        Some(w) => d.w(px(w)).flex_none(),
        None => d.flex_1(),
    }
}

const VIS: f32 = 30.;
const TYPE: f32 = 120.;
const ADDRESS: f32 = 110.;
const ACTIONS: f32 = 84.;

impl Render for LabelManager {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        label_sets::follow_game(cx);
        // Add to Label Manager: the form, on the address asked for.
        if let Some((address, serial)) = cx.try_global::<Request>().and_then(|r| r.0)
            && serial != self.seen_request
        {
            self.seen_request = serial;
            self.add(Some(address), window, cx);
        }
        let all = label_sets::sets(cx)
            .map(|s| (s.sets.clone(), s.game.clone(), s.version))
            .unwrap_or_default();
        let (sets, game, version) = all;
        let set = Self::set(cx);
        let locked = set.as_ref().is_some_and(LabelSetData::locked);
        let space = set
            .as_ref()
            .map(|s| s.space().to_owned())
            .unwrap_or_else(|| code_space(cx));
        let main_space = code_space(cx);
        let connected = target::is_connected(cx);
        let paused = target::is_paused(cx);
        let pauses = target::console(cx).map(|c| c.pauses).unwrap_or(0);

        let f = self.filter.read(cx).value().trim().to_lowercase();
        let type_filter = self.type_filter;
        let keep = |e: &LabelEntry| {
            type_filter.is_none_or(|t| e.type_name() == t)
                && (f.is_empty()
                    || e.address.to_lowercase().contains(&f)
                    || e.name.to_lowercase().contains(&f)
                    || e.comment
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&f))
        };
        let rows = set
            .as_ref()
            .map(|s| tree_rows(s, self.sort.0, self.sort.1, &self.expanded, &keep))
            .unwrap_or_default();
        let roots = rows.iter().filter(|r| r.depth == 0).count();
        let pages = roots.div_ceil(self.page_size).max(1);
        let page = self.page.min(pages - 1);
        // A page holds `page_size` roots and the members open under them.
        let mut root = -1isize;
        let shown: Vec<Row> = rows
            .into_iter()
            .filter(|r| {
                if r.depth == 0 {
                    root += 1;
                }
                root >= (page * self.page_size) as isize
                    && root < ((page + 1) * self.page_size) as isize
            })
            .collect();

        // Live values: on opening, on each pause and change, every half second while Live is on.
        let key = (
            shown
                .iter()
                .map(|r| r.entry.address.as_str())
                .collect::<Vec<_>>()
                .join("|"),
            pauses,
            version,
        );
        if connected && !shown.is_empty() && self.values_key.as_ref() != Some(&key) {
            self.values_key = Some(key);
            self.read_values(&shown, space.clone(), cx);
        }

        let weak = cx.entity().downgrade();
        let set_label = set
            .as_ref()
            .map(|s| s.set_name.clone())
            .unwrap_or_else(|| format!("{DEFAULT_SET} (new)"));
        let set_list = sets.clone();
        let toolbar = div()
            .flex()
            .flex_none()
            .flex_wrap()
            .items_center()
            .gap(px(6.))
            .px(px(8.))
            .py(px(3.))
            .bg(toolbar_bg())
            .border_b_1()
            .border_color(panel_border())
            .child(tool_button("lm-set", set_label).tooltip("The set labels are added to").dropdown_menu(
                move |mut menu, _, _| {
                    for s in &set_list {
                        let name = s.set_name.clone();
                        let text = format!(
                            "{}{} ({}){}",
                            if s.locked() { "🔒 " } else { "" },
                            s.set_name,
                            s.entries.len(),
                            match s.space() {
                                s if s == main_space => String::new(),
                                IOP_SPACE => " · IOP".into(),
                                s => format!(" · {s}"),
                            }
                        );
                        menu = menu.item(
                            PopupMenuItem::new(text).on_click(move |_, _, cx| label_sets::choose_set(cx, &name)),
                        );
                    }
                    menu
                },
            ))
            .child(
                tool("lm-new-set", Some(icons::NEW_FILE), "New Set", false, true)
                    .tooltip(|w, cx| Tooltip::new("Make a new label set for this game").build(w, cx))
                    .on_click(|_, window, cx| Self::new_set(window, cx)),
            )
            .child({
                let s = set.clone();
                tool("lm-rename-set", Some(icons::EDIT), "", false, s.is_some() && !locked)
                    .tooltip(|w, cx| Tooltip::new("Rename this set").build(w, cx))
                    .when_some(s.filter(|_| !locked), |d, s| d.on_click(move |_, window, cx| Self::rename_set(&s, window, cx)))
            })
            .child({
                let s = set.clone();
                tool("lm-delete-set", Some(icons::TRASH), "", false, s.is_some() && !locked)
                    .tooltip(|w, cx| Tooltip::new("Delete this set").build(w, cx))
                    .when_some(s.filter(|_| !locked), |d, s| d.on_click(move |_, window, cx| Self::delete_set(&s, window, cx)))
            })
            .child(
                tool("lm-add", Some(icons::ADD), "Add Label", true, !locked)
                    .tooltip(|w, cx| Tooltip::new("Add a label").build(w, cx))
                    .when(!locked, |d| {
                        d.on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.add(None, window, cx)))
                    }),
            )
            .child(div().flex_1())
            .child(
                tool("lm-import", Some(icons::CLOUD_DOWNLOAD), "", false, true)
                    .tooltip(|w, cx| Tooltip::new("Import a label set (Code Designer JSON)").build(w, cx))
                    .on_click(|_, window, cx| Self::import(window, cx)),
            )
            .child({
                let s = set.clone();
                tool("lm-export", Some(icons::CLOUD_UPLOAD), "", false, s.is_some())
                    .tooltip(|w, cx| Tooltip::new("Export this set").build(w, cx))
                    .when_some(s, |d, s| d.on_click(move |_, window, cx| Self::export(&s, window, cx)))
            })
            .child(
                tool("lm-live", None, "Live", self.live, true)
                    .tooltip(|w, cx| {
                        Tooltip::new("Read live values every half second (otherwise on opening and on each pause)")
                            .build(w, cx)
                    })
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| this.set_live(!this.live, cx))),
            )
            .child(
                div()
                    .font_family(theme::UI_FONT)
                    .text_size(px(11.))
                    .text_color(if paused { c(0xf0c040) } else { c(0x89d185) })
                    .child(if game.is_empty() { "no game".to_owned() } else { game.clone() }),
            );

        let weak_type = weak.clone();
        let weak_size = weak.clone();
        let filters = div()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(6.))
            .px(px(10.))
            .py(px(4.))
            .bg(widget_bg())
            .border_b_1()
            .border_color(panel_border())
            .child(div().w(px(280.)).child(Input::new(&self.filter).small()))
            .child(
                tool_button("lm-type", self.type_filter.unwrap_or("All types")).dropdown_menu(
                    move |mut menu, _, _| {
                        for t in std::iter::once(None).chain(LABEL_TYPES.iter().map(|t| Some(*t))) {
                            let weak = weak_type.clone();
                            menu = menu.item(
                                PopupMenuItem::new(t.unwrap_or("All types"))
                                    .checked(t == type_filter)
                                    .on_click(move |_, _, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            this.type_filter = t;
                                            this.page = 0;
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                        menu
                    },
                ),
            )
            .child(div().flex_1())
            .child(
                tool("lm-prev", Some(icons::CHEVRON_LEFT), "", false, page > 0)
                    .tooltip(|w, cx| Tooltip::new("Previous page").build(w, cx))
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        this.page = page.saturating_sub(1);
                        cx.notify();
                    })),
            )
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .text_size(px(11.5))
                    .whitespace_nowrap()
                    .child(format!("Page {} of {pages}", page + 1))
                    .child(
                        div()
                            .text_color(theme::description_foreground())
                            .child(format!("({roots} labels)")),
                    ),
            )
            .child(
                tool(
                    "lm-next",
                    Some(icons::CHEVRON_RIGHT),
                    "",
                    false,
                    page + 1 < pages,
                )
                .tooltip(|w, cx| Tooltip::new("Next page").build(w, cx))
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    if page + 1 < pages {
                        this.page = page + 1;
                        cx.notify();
                    }
                })),
            )
            .child(
                tool_button("lm-page-size", format!("{} / page", self.page_size)).dropdown_menu(
                    move |mut menu, _, _| {
                        for n in PAGE_SIZES {
                            let weak = weak_size.clone();
                            menu = menu.item(PopupMenuItem::new(format!("{n} / page")).on_click(
                                move |_, _, cx| {
                                    let _ = weak.update(cx, |this, cx| {
                                        this.page_size = n;
                                        this.page = 0;
                                        cx.notify();
                                    });
                                },
                            ));
                        }
                        menu
                    },
                ),
            );

        let sort = self.sort;
        let header = |id: &'static str,
                      text: &'static str,
                      column: Option<Column>,
                      width: Option<f32>,
                      cx: &mut Context<Self>| {
            let mark = match column {
                Some(col) if sort.0 == col => {
                    if sort.1 {
                        " ▼"
                    } else {
                        " ▲"
                    }
                }
                _ => "",
            };
            cell(width)
                .id(id)
                .py(px(3.))
                .text_size(px(10.5))
                .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                .text_color(theme::description_foreground())
                .child(format!("{}{mark}", text.to_uppercase()))
                .when_some(column, |d, col| {
                    d.cursor_pointer()
                        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                            this.sort = (
                                col,
                                if this.sort.0 == col {
                                    !this.sort.1
                                } else {
                                    false
                                },
                            );
                            cx.notify();
                        }))
                })
        };
        let head = div()
            .flex()
            .flex_none()
            .bg(widget_bg())
            .border_b_1()
            .border_color(panel_border())
            .child(cell(Some(VIS)))
            .child(header(
                "lm-h-type",
                "Type",
                Some(Column::Type),
                Some(TYPE),
                cx,
            ))
            .child(header(
                "lm-h-address",
                "Address",
                Some(Column::Address),
                Some(ADDRESS),
                cx,
            ))
            .child(header("lm-h-live", "Live Value", None, None, cx))
            .child(header("lm-h-name", "Name", Some(Column::Name), None, cx))
            .child(header(
                "lm-h-comment",
                "Comment",
                Some(Column::Comment),
                None,
                cx,
            ))
            .child(cell(Some(ACTIONS)));

        let editing = self.form.as_ref().and_then(|f| f.original.clone());
        let mut body: Vec<AnyElement> = Vec::new();
        for (ix, row) in shown.iter().enumerate() {
            let e = row.entry.clone();
            let kind = e.type_name().to_owned();
            let open = self.expanded.contains(&e.address);
            let (badge_text, badge_bg, badge_fg) = badge(&kind);
            let value = if kind == "Function" {
                String::new()
            } else if e.parent_address.is_some() && self.where_.get(&e.address) == Some(&None) {
                "null".into()
            } else {
                self.values.get(&e.address).cloned().unwrap_or_else(|| {
                    if connected {
                        "…".into()
                    } else {
                        String::new()
                    }
                })
            };
            let address_text = if e.parent_address.is_some() {
                format!("+0x{:X}", e.offset.unwrap_or(0))
            } else {
                e.address.clone()
            };
            let can_have_members =
                matches!(kind.as_str(), "Pointer" | "Struct" | "Array" | "LinkedList");
            let set_name = set.as_ref().map(|s| s.set_name.clone()).unwrap_or_default();
            let (e_vis, e_tw, e_go, e_add, e_edit, e_del, e_dbl) = (
                e.clone(),
                e.address.clone(),
                e.clone(),
                e.address.clone(),
                e.clone(),
                e.clone(),
                e.clone(),
            );
            body.push(
                div()
                    .id(SharedString::from(format!("lm-row-{ix}")))
                    .flex()
                    .items_center()
                    .h(px(24.))
                    .font_family(theme::MONO_FONT)
                    .text_size(px(11.5))
                    .when(e.hidden, |d| d.opacity(0.55))
                    .when(editing.as_deref() == Some(e.address.as_str()), |d| {
                        d.bg(c(0x264f78))
                    })
                    .hover(|s| s.bg(rgba(0xffffff0d)))
                    .when(!locked, |d| {
                        d.on_click(cx.listener(move |this, ev: &ClickEvent, window, cx| {
                            if ev.click_count() == 2 {
                                this.edit(&e_dbl, window, cx);
                            }
                        }))
                    })
                    .child(
                        cell(Some(VIS)).child(
                            parts::action_button(
                                SharedString::from(format!("lm-vis-{ix}")),
                                if e.hidden {
                                    icons::EYE_CLOSED
                                } else {
                                    icons::EYE
                                },
                            )
                            .tooltip(move |w, cx| {
                                Tooltip::new(if e_vis.hidden {
                                    "Hidden from the listing: show"
                                } else {
                                    "Shown in the listing: hide"
                                })
                                .build(w, cx)
                            })
                            .when(!locked, |d| {
                                let (set_name, e) = (set_name.clone(), e.clone());
                                d.on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    label_sets::put_entry(
                                        cx,
                                        &set_name,
                                        LabelEntry {
                                            hidden: !e.hidden,
                                            ..e.clone()
                                        },
                                    )
                                })
                            }),
                        ),
                    )
                    .child(
                        cell(Some(TYPE))
                            .pl(px(8. + row.depth as f32 * 14.))
                            .gap(px(2.))
                            .child(if row.children > 0 {
                                parts::action_button(
                                    SharedString::from(format!("lm-tw-{ix}")),
                                    if open {
                                        icons::CHEVRON_DOWN
                                    } else {
                                        icons::CHEVRON_RIGHT
                                    },
                                )
                                .size(px(18.))
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                    cx.stop_propagation();
                                    if !this.expanded.remove(&e_tw) {
                                        this.expanded.insert(e_tw.clone());
                                    }
                                    cx.notify();
                                }))
                                .into_any_element()
                            } else {
                                div().w(px(18.)).flex_none().into_any_element()
                            })
                            .child(
                                div()
                                    .min_w(px(40.))
                                    .px(px(5.))
                                    .rounded(px(3.))
                                    .text_size(px(10.5))
                                    .flex()
                                    .justify_center()
                                    .bg(badge_bg)
                                    .text_color(badge_fg)
                                    .child(badge_text),
                            ),
                    )
                    .child(
                        cell(Some(ADDRESS)).child(
                            div()
                                .id(SharedString::from(format!("lm-go-{ix}")))
                                .text_color(c(0xc586c0))
                                .cursor_pointer()
                                .hover(|s| s.underline())
                                .child(address_text)
                                .tooltip({
                                    let tip = match (
                                        e.parent_address.is_some(),
                                        self.where_.get(&e.address),
                                    ) {
                                        (true, Some(Some(at))) => {
                                            format!("{}\n= 0x{at:08X} now", e.address)
                                        }
                                        (true, _) => format!(
                                            "{}\n= (null pointer on the way) now",
                                            e.address
                                        ),
                                        _ => "Go to it in Disassembly".into(),
                                    };
                                    move |w, cx| Tooltip::new(tip.clone()).build(w, cx)
                                })
                                .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                    cx.stop_propagation();
                                    this.go_to(&e_go, window, cx);
                                })),
                        ),
                    )
                    .child(cell(None).text_color(live_colour(&kind)).child(value))
                    .child(
                        cell(None)
                            .text_color(c(0x4ec9b0))
                            .child(e.name.clone())
                            .when(e.dynamic, |d| {
                                d.child(
                                    div()
                                        .ml(px(6.))
                                        .text_size(px(9.))
                                        .text_color(c(0x89d185))
                                        .child("●"),
                                )
                            }),
                    )
                    .child(
                        cell(None)
                            .font_family(theme::UI_FONT)
                            .text_color(theme::description_foreground())
                            .child(e.comment.clone().unwrap_or_default()),
                    )
                    .child(
                        cell(Some(ACTIONS))
                            .justify_end()
                            .gap(px(2.))
                            .when(can_have_members && !locked, |d| {
                                d.child(
                                    parts::action_button(
                                        SharedString::from(format!("lm-member-{ix}")),
                                        icons::ADD,
                                    )
                                    .tooltip(|w, cx| Tooltip::new("Add a member").build(w, cx))
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            cx.stop_propagation();
                                            this.add_member(&e_add, window, cx)
                                        },
                                    )),
                                )
                            })
                            .when(!locked, |d| {
                                d.child(
                                    parts::action_button(
                                        SharedString::from(format!("lm-edit-{ix}")),
                                        icons::EDIT,
                                    )
                                    .tooltip(|w, cx| Tooltip::new("Edit").build(w, cx))
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            cx.stop_propagation();
                                            this.edit(&e_edit, window, cx)
                                        },
                                    )),
                                )
                                .child(
                                    parts::action_button(
                                        SharedString::from(format!("lm-del-{ix}")),
                                        icons::TRASH,
                                    )
                                    .tooltip(|w, cx| Tooltip::new("Delete").build(w, cx))
                                    .on_click(cx.listener(
                                        move |this, _: &ClickEvent, window, cx| {
                                            cx.stop_propagation();
                                            this.remove(&e_del, window, cx)
                                        },
                                    )),
                                )
                            }),
                    )
                    .into_any_element(),
            );
        }
        if body.is_empty() {
            let text = match &set {
                Some(_) if !f.is_empty() || type_filter.is_some() => "No labels match.",
                Some(_) => {
                    "No labels in this set yet. Add one, or right-click in Disassembly and Add Label."
                }
                None => {
                    "No label sets for this game yet. Add a label to make one, or import a set from Code Designer."
                }
            };
            body.push(
                div()
                    .p(px(16.))
                    .text_color(theme::description_foreground())
                    .text_size(px(12.5))
                    .child(text)
                    .into_any_element(),
            );
        }

        div()
            .id("label-manager")
            .key_context("LabelManager")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::editor_bg())
            .font_family(theme::UI_FONT)
            .text_size(px(12.5))
            .text_color(theme::foreground())
            .child(toolbar)
            .child(filters)
            .child(head)
            .child(
                div()
                    .id("lm-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(body),
            )
            .when(self.form.is_some(), |d| d.child(self.render_form(cx)))
    }
}

impl LabelManager {
    fn render_form(&mut self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let Some(form) = &self.form else { return div() };
        let weak = cx.entity().downgrade();
        let label = |text: &'static str| {
            div()
                .w(px(90.))
                .flex_none()
                .text_size(px(11.5))
                .text_color(theme::description_foreground())
                .child(text)
        };
        let field = |text: &'static str, input: &Entity<InputState>| {
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(label(text))
                .child(
                    div()
                        .w(px(420.))
                        .font_family(theme::MONO_FONT)
                        .child(Input::new(input).small()),
                )
        };
        let title = match (&form.original, &form.parent) {
            (Some(_), _) => format!("Edit {}", self.fields.name.read(cx).value()),
            (None, Some(_)) => "Add a member".into(),
            _ => "Add a label".into(),
        };
        let (weak_type, weak_value) = (weak.clone(), weak.clone());
        let current_type = form.kind.clone();
        let current_value = form.value_type.clone();
        let check = |id: &'static str, text: &'static str, on: bool, flip: fn(&mut Form)| {
            let weak = weak.clone();
            div()
                .id(id)
                .flex()
                .items_center()
                .gap(px(6.))
                .cursor_pointer()
                .child(
                    div()
                        .size(px(16.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(3.))
                        .bg(theme::input_bg())
                        .border_1()
                        .border_color(theme::input_border())
                        .when(on, |d| {
                            d.child(icon(icons::CHECK, px(14.)).text_color(theme::foreground()))
                        }),
                )
                .child(text)
                .on_click(move |_, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        if let Some(f) = &mut this.form {
                            flip(f);
                        }
                        cx.notify();
                    });
                })
        };
        div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(5.))
            .border_t_1()
            .border_color(panel_border())
            .px(px(12.))
            .pt(px(8.))
            .pb(px(10.))
            .bg(widget_bg())
            .child(
                div()
                    .text_size(px(11.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .text_color(theme::description_foreground())
                    .mb(px(1.))
                    .child(title.to_uppercase()),
            )
            .child(div().flex().items_center().gap(px(10.)).child(label("Type")).child(
                tool_button("lm-form-type", current_type.clone()).dropdown_menu(move |mut menu, _, _| {
                    for t in LABEL_TYPES {
                        let weak = weak_type.clone();
                        menu = menu.item(PopupMenuItem::new(t).checked(t == current_type).on_click(move |_, _, cx| {
                            let _ = weak.update(cx, |this, cx| {
                                if let Some(f) = &mut this.form {
                                    f.kind = t.to_owned();
                                }
                                cx.notify();
                            });
                        }));
                    }
                    menu
                }),
            ))
            .when_some(form.parent.clone(), |d, parent| {
                d.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(label("Parent"))
                        .child(div().font_family(theme::MONO_FONT).text_color(theme::description_foreground()).child(parent)),
                )
                .child(field("Offset", &self.fields.offset))
            })
            .when(form.parent.is_none(), |d| d.child(field("Address", &self.fields.address)))
            .child(field("Name", &self.fields.name))
            .child(field("Comment", &self.fields.comment))
            .child(div().flex().items_center().gap(px(10.)).child(label("Value type")).child(
                tool_button("lm-form-value", if current_value.is_empty() { "(by type)".to_owned() } else { current_value.clone() })
                    .dropdown_menu(move |mut menu, _, _| {
                        for t in std::iter::once("").chain(VALUE_TYPES) {
                            let weak = weak_value.clone();
                            menu = menu.item(
                                PopupMenuItem::new(if t.is_empty() { "(by type)" } else { t })
                                    .checked(t == current_value)
                                    .on_click(move |_, _, cx| {
                                        let _ = weak.update(cx, |this, cx| {
                                            if let Some(f) = &mut this.form {
                                                f.value_type = t.to_owned();
                                            }
                                            cx.notify();
                                        });
                                    }),
                            );
                        }
                        menu
                    }),
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(label("Flags"))
                    .child(
                        div()
                            .flex()
                            .gap(px(14.))
                            .child(check("lm-form-dynamic", "Live value", form.dynamic, |f| f.dynamic = !f.dynamic))
                            .child(check("lm-form-hidden", "Hidden", form.hidden, |f| f.hidden = !f.hidden)),
                    ),
            )
            .when(form.kind == "Function", |d| {
                d.child(field("Arguments", &self.fields.args)).child(field("Returns", &self.fields.rets))
            })
            .when(form.kind == "Array", |d| d.child(field("Stride", &self.fields.stride)).child(field("Count", &self.fields.count)))
            .when(form.kind == "LinkedList", |d| {
                d.child(field("Next at", &self.fields.next)).child(field("Node size", &self.fields.node_size))
            })
            .when(form.kind == "Pointer" || form.kind == "Struct", |d| {
                d.child(div().mt(px(1.)).text_size(px(11.5)).text_color(theme::description_foreground()).child(
                    "The address holds a pointer; members are at offsets from where it points. Add them with + on its row.",
                ))
            })
            .when_some(self.problem.clone(), |d, p| d.child(div().text_color(c(0xf48771)).child(p)))
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .mt(px(3.))
                    .child(
                        tool("lm-form-save", None, "Save", true, true)
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.save(window, cx))),
                    )
                    .child(tool("lm-form-cancel", None, "Cancel", false, true).on_click(cx.listener(
                        |this, _: &ClickEvent, _, cx| {
                            this.form = None;
                            this.problem = None;
                            cx.notify();
                        },
                    ))),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(address: &str, parent: Option<&str>, offset: Option<u64>, name: &str) -> LabelEntry {
        LabelEntry {
            address: address.into(),
            parent_address: parent.map(str::to_owned),
            offset,
            name: name.into(),
            ..Default::default()
        }
    }

    #[test]
    fn lists_members_under_their_parent_when_expanded() {
        let set = LabelSetData {
            set_name: "s".into(),
            entries: vec![
                entry("0x00200000", None, None, "B"),
                entry("0x00100000", None, None, "A"),
                entry("0x00100000:+0x0008", Some("0x00100000"), Some(8), "second"),
                entry("0x00100000:+0x0004", Some("0x00100000"), Some(4), "first"),
            ],
            ..Default::default()
        };
        let names = |rows: &[Row]| {
            rows.iter()
                .map(|r| r.entry.name.clone())
                .collect::<Vec<_>>()
        };
        let closed = tree_rows(&set, Column::Address, false, &HashSet::new(), &|_| true);
        assert_eq!(names(&closed), ["A", "B"]);
        assert_eq!(closed[0].children, 2);
        let open: HashSet<String> = ["0x00100000".to_owned()].into();
        assert_eq!(
            names(&tree_rows(&set, Column::Address, false, &open, &|_| true)),
            ["A", "first", "second", "B"]
        );
        assert_eq!(
            names(&tree_rows(
                &set,
                Column::Name,
                true,
                &HashSet::new(),
                &|_| true
            )),
            ["B", "A"]
        );
    }
}
