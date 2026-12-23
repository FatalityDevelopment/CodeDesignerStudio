//! The Map Editor's page: the tools across the top, what the map places, its models and its problems on the left, the
//! map in 3D, and what is selected on the right.

use std::path::{Path, PathBuf};

use gpui_kit::{
    AnyElement, App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, MouseButton, MouseMoveEvent, ParentElement, PathPromptOptions, Render,
    ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, Subscription,
    UniformListScrollHandle, Window,
    component::{
        Sizable,
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb, uniform_list,
};
use map_editor::{
    gizmo::Tool,
    matrix::{compose, position_of, scale_of, yaw_of},
    scene::{Layer, Scene, Target},
    zipper::geo::At,
};
use serde_json::{Value, json};

use super::{
    maps::{self, Map},
    viewport::{CHANNEL, Pick, Viewport, move_op},
};
use crate::{
    base::{
        icons::{self, Glyph, icon},
        storage,
    },
    platform::{commands, configuration, dialogs, notifications},
    theme,
    workbench::{page, parts, quick_input},
};

const ERROR: u32 = 0xf48771;
const WARNING: u32 = 0xcca700;
const LIST_KEY: &str = "mapEditor.listWidth";
const LIST_WIDTH: f32 = 270.;

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Placed,
    Models,
    Problems,
}

/// A row of the list on the left.
#[derive(Clone)]
struct Row {
    icon: Glyph,
    color: Option<u32>,
    text: SharedString,
    detail: SharedString,
    goes: Goes,
}

#[derive(Clone, PartialEq)]
enum Goes {
    Nowhere,
    To(Pick),
    /// Picks the model up, to place it.
    Place(String),
}

/// The numbers and names on the right.
#[derive(Clone, Copy, PartialEq)]
enum Field {
    At(usize),
    Yaw,
    Scale,
    Name,
    Team,
}

const FIELDS: [(Field, &str); 7] = [
    (Field::At(0), "X"),
    (Field::At(1), "Y"),
    (Field::At(2), "Z"),
    (Field::Yaw, "Yaw"),
    (Field::Scale, "Scale"),
    (Field::Name, "Name"),
    (Field::Team, "Team"),
];

pub struct MapPage {
    path: PathBuf,
    focus: FocusHandle,
    open: Option<(Entity<Map>, Entity<Viewport>)>,
    problem: Option<String>,
    tab: Tab,
    query: Entity<InputState>,
    rows: Vec<Row>,
    /// What the rows were made of.
    rows_of: Option<(u64, Tab, String)>,
    list: UniformListScrollHandle,
    fields: Vec<Entity<InputState>>,
    /// What the fields were filled with: the selected thing, at a revision.
    filled: Option<(Pick, u64)>,
    list_width: f32,
    sizing: Option<(f32, f32)>,
    watching: Vec<Subscription>,
}

impl MapPage {
    pub fn new(path: PathBuf, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let query = cx.new(|cx| InputState::new(window, cx).placeholder("Filter"));
        let mut watching = vec![cx.subscribe(&query, |_, _, e, cx| {
            if matches!(e, InputEvent::Change) {
                cx.notify();
            }
        })];
        let fields: Vec<_> = FIELDS
            .iter()
            .map(|_| cx.new(|cx| InputState::new(window, cx)))
            .collect();
        for (state, (field, _)) in fields.iter().zip(FIELDS) {
            watching.push(cx.subscribe(state, move |this: &mut Self, _, e, cx| {
                if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.enter(field, cx);
                }
            }));
        }
        cx.on_release(|this, cx| {
            if let Some((map, _)) = this.open.take() {
                map.update(cx, |m, _| m.pages -= 1);
                // Closing asked about unsaved edits already.
                if map.read(cx).pages == 0 {
                    maps::close(&map, cx);
                }
            }
        })
        .detach();
        let weak = cx.entity().downgrade();
        let from = path.clone();
        cx.defer(move |cx| {
            maps::open(from, cx, move |map, cx| {
                let _ = weak.update(cx, |this, cx| this.opened(map, cx));
            })
        });
        Self {
            path,
            focus: cx.focus_handle(),
            open: None,
            problem: None,
            tab: Tab::Placed,
            query,
            rows: Vec::new(),
            rows_of: None,
            list: UniformListScrollHandle::new(),
            fields,
            filled: None,
            list_width: storage::get_f32(LIST_KEY, LIST_WIDTH),
            sizing: None,
            watching,
        }
    }

    fn opened(&mut self, map: Result<Entity<Map>, String>, cx: &mut Context<Self>) {
        match map {
            Ok(map) => {
                map.update(cx, |m, _| m.pages += 1);
                let view = cx.new(|cx| Viewport::new(map.clone(), cx));
                self.watching.push(cx.observe(&map, |_, _, cx| cx.notify()));
                self.watching
                    .push(cx.observe(&view, |_, _, cx| cx.notify()));
                self.open = Some((map, view));
            }
            Err(e) => self.problem = Some(e),
        }
        cx.notify();
    }

    #[cfg(test)]
    pub fn view(&self) -> Option<Entity<Viewport>> {
        self.open.as_ref().map(|(_, v)| v.clone())
    }

    pub fn is_dirty(&self, cx: &App) -> bool {
        self.open
            .as_ref()
            .is_some_and(|(m, _)| !m.read(cx).dirty.is_empty())
    }

    /// Writes the edits over the map's own file.
    pub fn save(&mut self, cx: &mut Context<Self>) {
        self.save_to(None, cx);
    }

    fn save_to(&mut self, to: Option<&Path>, cx: &mut Context<Self>) {
        let Some((map, _)) = self.open.clone() else {
            return;
        };
        match map.update(cx, |m, cx| m.save(to, cx)) {
            Ok(_) => {
                if let Some(to) = to {
                    notifications::info(cx, format!("Saved a copy to {}.", to.display()));
                }
            }
            Err(e) => notifications::error(cx, e, CHANNEL),
        }
        cx.notify();
    }

    fn save_copy(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let dir = self.path.parent().unwrap_or(Path::new("")).to_owned();
        let stem = self.path.file_stem().unwrap_or_default();
        let name = format!("{}.ZDB", stem.to_string_lossy());
        let types = super::package_types();
        let picked = dialogs::save_file(window, cx, "Save Map To", &dir, &name, &types);
        cx.spawn(async move |this, cx| {
            if let Some(to) = picked.await {
                let _ = this.update(cx, |this, cx| this.save_to(Some(&to), cx));
            }
        })
        .detach();
    }

    fn save_pack(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((map, _)) = self.open.clone() else {
            return;
        };
        let ask = move |name: String, _: &mut Window, cx: &mut App| {
            let map = map.clone();
            let picked = dialogs::prompt_for_paths(
                cx,
                PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some("Save the Pack Here".into()),
                },
            );
            cx.spawn(async move |cx| {
                let Ok(Ok(Some(dirs))) = picked.await else {
                    return;
                };
                let Some(dir) = dirs.first() else { return };
                cx.update(|cx| {
                    let card = configuration::get_string(cx, "mapEditor.folderCard");
                    let card =
                        Some(PathBuf::from(card.trim())).filter(|c| !c.as_os_str().is_empty());
                    let written = map.read(cx).session.save_pack(&name, dir, card.as_deref());
                    match written {
                        Ok(files) => {
                            let files: Vec<_> =
                                files.iter().map(|f| f.display().to_string()).collect();
                            notifications::info(cx, format!("Wrote {}.", files.join(", ")));
                        }
                        Err(e) => notifications::error(cx, e, CHANNEL),
                    }
                });
            })
            .detach();
        };
        let about = "The pack's name: m and up to 6 letters and digits (mfrst)";
        quick_input::prompt(about, ask, window, cx);
    }

    fn undo(&mut self, redo: bool, cx: &mut Context<Self>) {
        if let Some((map, _)) = self.open.clone()
            && let Err(e) = map.update(cx, |m, cx| if redo { m.redo(cx) } else { m.undo(cx) })
        {
            notifications::info(cx, e);
        }
    }

    fn with_view(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Viewport, &mut Context<Viewport>),
    ) {
        if let Some((_, view)) = &self.open {
            view.update(cx, f);
        }
    }

    // ── What is selected ─────────────────────────────────────────────────────

    /// The value a field shows for what is selected; none where it has no such thing.
    fn value(scene: &Scene, target: Target, field: Field) -> Option<String> {
        let m = scene.items[scene.item(&target)?].matrix;
        let number = |v: f32| {
            let text = format!("{v:.3}");
            let text = text.trim_end_matches('0').trim_end_matches('.');
            if text == "-0" { "0" } else { text }.to_owned()
        };
        match (field, target) {
            // A point's height is the floor's.
            (Field::At(1) | Field::Yaw | Field::Scale, Target::Point(_)) => None,
            (Field::Name | Field::Team, Target::Instance(_)) => None,
            (Field::At(k), Target::Point(i)) => {
                let p = &scene.points[i];
                Some(number(if k == 0 { p.x } else { p.z }))
            }
            (Field::At(k), _) => Some(number(position_of(&m)[k])),
            (Field::Yaw, _) => Some(number(yaw_of(&m))),
            (Field::Scale, _) => Some(number(scale_of(&m))),
            (Field::Name, Target::Point(i)) => Some(scene.points[i].name.clone()),
            (Field::Team, Target::Point(i)) => Some(scene.points[i].team.to_string()),
        }
    }

    /// Makes the edit a field was given.
    fn enter(&mut self, field: Field, cx: &mut Context<Self>) {
        let Some((map, view)) = self.open.clone() else {
            return;
        };
        let i = FIELDS.iter().position(|(f, _)| *f == field).unwrap_or(0);
        let text = self.fields[i].read(cx).value().trim().to_owned();
        // The fields show another thing, or as it was before an edit: not what was typed for this one.
        let (Some(pick), Some(scene)) =
            (view.read(cx).selected.clone(), map.read(cx).scene.clone())
        else {
            return;
        };
        if self.filled != Some((pick.clone(), map.read(cx).session.revision)) {
            return;
        }
        let Some(target) = pick.target(&scene) else {
            return;
        };
        let before = Self::value(&scene, target, field);
        if before.is_none() || before.as_deref() == Some(&text) {
            return;
        }
        // Whatever comes of it, the fields show what is so then.
        self.filled = None;
        cx.notify();
        let mut next = pick.clone();
        let op = match (&pick, field) {
            (Pick::Point(name), Field::Name) => {
                next = Pick::Point(text.clone());
                json!({ "op": "setPoint", "name": name, "newName": text })
            }
            (Pick::Point(name), Field::Team) => match text.parse::<u8>() {
                Ok(team) => json!({ "op": "setPoint", "name": name, "team": team }),
                Err(_) => return notifications::error(cx, "A team is a number.", CHANNEL),
            },
            _ => {
                let Ok(v) = text.parse::<f32>() else {
                    let text = format!("\"{text}\" is not a number.");
                    return notifications::error(cx, text, CHANNEL);
                };
                let Some(item) = scene.item(&target) else {
                    return;
                };
                let mut m = scene.items[item].matrix;
                match field {
                    Field::At(k) => m[12 + k] = v,
                    Field::Yaw => {
                        let at = position_of(&m);
                        let turn = compose([0.; 3], v - yaw_of(&m), 1.);
                        m = map_editor::matrix::multiply(&turn, &m);
                        m[12..15].copy_from_slice(&at);
                    }
                    _ if v > 0. => {
                        let by = v / scale_of(&m).max(1e-6);
                        for axis in [0, 4, 8] {
                            for n in &mut m[axis..axis + 3] {
                                *n *= by;
                            }
                        }
                    }
                    _ => return notifications::error(cx, "A scale is more than 0.", CHANNEL),
                }
                move_op(&pick, &m, !matches!(field, Field::At(_)))
            }
        };
        view.update(cx, |v, cx| {
            if v.edit(&op, cx).is_some() && next != pick {
                v.select(Some(next), cx);
            }
        });
    }

    /// Fills the fields for another selection, or after an edit, but not while one is being typed in.
    fn fill(
        &mut self,
        scene: &Scene,
        now: (Pick, u64),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.filled.as_ref() == Some(&now) {
            return;
        }
        let Some(target) = now.0.target(scene) else {
            return;
        };
        for (state, (field, _)) in self.fields.iter().zip(FIELDS) {
            let value = Self::value(scene, target, field).unwrap_or_default();
            if state.read(cx).value() != value {
                state.update(cx, |s, cx| s.set_value(value, window, cx));
            }
        }
        self.filled = Some(now);
    }

    fn inspector(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (map, view) = self.open.clone()?;
        let pick = view.read(cx).selected.clone()?;
        let m = map.read(cx);
        let (scene, revision, current) = (m.scene.clone()?, m.session.revision, m.is_current());
        let target = pick.target(&scene)?;
        if current {
            self.fill(&scene, (pick, revision), window, cx);
        }
        let (title, about) = match target {
            Target::Instance(i) => {
                let i = &scene.instances[i];
                let kind = match i.at {
                    At::Geo(n) => format!("Prop, record {n}"),
                    At::Clutter(n) => format!("Clutter {n}"),
                };
                let mut about = vec![kind, format!("Model: {}", i.model)];
                if !i.resolved {
                    about.push("The package does not have this model.".into());
                }
                if !i.path.is_empty() {
                    about.push(i.path.clone());
                }
                (i.name.clone(), about)
            }
            Target::Point(i) => {
                let p = &scene.points[i];
                let cell = format!("Cell {}, {}", p.cell[0], p.cell[1]);
                (p.name.clone(), vec![p.kind.name().to_owned(), cell])
            }
        };
        let fields = self
            .fields
            .iter()
            .zip(FIELDS)
            .filter(|(_, (field, _))| Self::value(&scene, target, *field).is_some())
            .map(|(state, (_, label))| {
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().w(px(42.)).flex_none().child(page::muted(label)))
                    .child(div().flex_1().child(Input::new(state).small()))
            });
        Some(
            div()
                .id("map-inspector")
                .w(px(220.))
                .flex_none()
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap(px(6.))
                .p(px(12.))
                .border_l_1()
                .border_color(theme::widget_border())
                .child(page::section_title(title))
                .children(about.into_iter().map(page::muted))
                .children(fields)
                .into_any_element(),
        )
    }

    // ── The list ─────────────────────────────────────────────────────────────

    fn make_rows(&self, m: &Map, words: &str) -> Vec<Row> {
        let mut rows = Vec::new();
        match (self.tab, &m.scene) {
            (Tab::Placed, Some(scene)) => {
                for (n, i) in scene.instances.iter().enumerate() {
                    let layer = Layer::of(i);
                    if matches!(layer, Layer::World | Layer::Sky) {
                        continue;
                    }
                    let clutter = layer == Layer::Clutter;
                    rows.push(Row {
                        icon: if clutter {
                            icons::SYMBOL_MISC
                        } else {
                            icons::PACKAGE
                        },
                        color: (!i.resolved).then_some(WARNING),
                        text: i.name.clone().into(),
                        detail: if i.name == i.model {
                            "".into()
                        } else {
                            i.model.clone().into()
                        },
                        goes: Goes::To(Pick::of(scene, Target::Instance(n))),
                    });
                }
                for (n, p) in scene.points.iter().enumerate() {
                    rows.push(Row {
                        icon: icons::TARGET,
                        color: None,
                        text: p.name.clone().into(),
                        detail: p.kind.name().into(),
                        goes: Goes::To(Pick::of(scene, Target::Point(n))),
                    });
                }
            }
            (Tab::Placed, None) => {}
            (Tab::Models, _) => {
                for model in m.session.package.models() {
                    let kind = model.kind.name();
                    let placed = matches!(kind, "prop" | "library");
                    rows.push(Row {
                        icon: icons::LAYERS,
                        color: None,
                        text: model.name.clone().into(),
                        detail: kind.into(),
                        goes: if placed {
                            Goes::Place(model.name.clone())
                        } else {
                            Goes::Nowhere
                        },
                    });
                }
            }
            (Tab::Problems, scene) => {
                let found = m.session.validate(None);
                for p in found["problems"].as_array().into_iter().flatten() {
                    rows.push(problem_row(p, scene.as_deref()));
                }
            }
        }
        rows.retain(|r| {
            let text = format!("{} {}", r.text, r.detail).to_lowercase();
            words.split_whitespace().all(|w| text.contains(w))
        });
        rows
    }

    fn list(&mut self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (map, view) = self.open.clone()?;
        let words = self.query.read(cx).value().to_lowercase();
        let m = map.read(cx);
        // The list follows the scene, which is a moment behind an edit.
        if m.is_current() {
            let of = (m.session.revision, self.tab, words);
            if self.rows_of.as_ref() != Some(&of) {
                self.rows = self.make_rows(m, &of.2);
                self.rows_of = Some(of);
            }
        }
        let on = {
            let v = view.read(cx);
            v.placing
                .clone()
                .map(Goes::Place)
                .or(v.selected.clone().map(Goes::To))
        };
        let tab = |this: &Self, tab: Tab, label: &'static str| {
            let on = this.tab == tab;
            div()
                .id(label)
                .px(px(8.))
                .py(px(4.))
                .cursor_pointer()
                .border_b_1()
                .border_color(if on {
                    theme::focus_border()
                } else {
                    gpui_kit::rgba(0)
                })
                .text_color(if on {
                    theme::panel_title_active_fg()
                } else {
                    theme::panel_title_inactive_fg()
                })
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.tab = tab;
                    this.list.scroll_to_item(0, ScrollStrategy::Top);
                    cx.notify();
                }))
        };
        let tabs = div()
            .flex()
            .px(px(6.))
            .child(tab(self, Tab::Placed, "Placed"))
            .child(tab(self, Tab::Models, "Models"))
            .child(tab(self, Tab::Problems, "Problems"));
        let (rows, weak) = (self.rows.clone(), cx.entity().downgrade());
        let empty = rows.is_empty().then(|| {
            let text = match self.tab {
                Tab::Problems if self.query.read(cx).value().is_empty() => "Nothing is wrong.",
                _ => "Nothing matches.",
            };
            div().p(px(12.)).child(page::muted(text))
        });
        let list = uniform_list("map-list", rows.len(), move |range, _, _| {
            range
                .map(|i| {
                    let row = rows[i].clone();
                    let selected = row.goes != Goes::Nowhere && on.as_ref() == Some(&row.goes);
                    let (weak, goes) = (weak.clone(), row.goes);
                    let whole = row.text.clone();
                    div()
                        .id(("map-row", i))
                        .h(px(22.))
                        .w_full()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .px(px(8.))
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::list_hover()))
                        .when(selected, |d| d.bg(theme::list_active_selection()))
                        .child(
                            icon(row.icon, px(14.))
                                .when_some(row.color, |i, c| i.text_color(rgb(c))),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(row.text))
                        .child(page::muted(row.detail).flex_none().text_size(px(11.)))
                        .tooltip(move |window, cx| Tooltip::new(whole.clone()).build(window, cx))
                        .on_click(move |e, _, cx| {
                            let twice = e.click_count() == 2;
                            let _ = weak.update(cx, |this, cx| this.go(goes.clone(), twice, cx));
                        })
                })
                .collect()
        })
        .track_scroll(&self.list)
        .flex_1();
        Some(
            div()
                .w(px(self.list_width))
                .flex_none()
                .flex()
                .flex_col()
                .min_h_0()
                .gap(px(4.))
                .child(tabs)
                .child(
                    div()
                        .px(px(8.))
                        .child(Input::new(&self.query).small().cleanable(true)),
                )
                .children(empty)
                .child(list)
                .into_any_element(),
        )
    }

    /// A row was clicked: selects its thing (twice: goes to it), or picks its model up.
    fn go(&mut self, goes: Goes, twice: bool, cx: &mut Context<Self>) {
        self.with_view(cx, |v, cx| match goes {
            Goes::Nowhere => {}
            Goes::To(pick) => {
                v.placing = None;
                v.select(Some(pick), cx);
                if twice {
                    v.frame_selected(cx);
                }
            }
            Goes::Place(model) => {
                v.placing = (twice || v.placing.as_ref() != Some(&model)).then_some(model);
                v.select(None, cx);
            }
        });
    }

    // ── The tools ────────────────────────────────────────────────────────────

    fn toolbar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let (map, view) = self.open.as_ref()?;
        let (m, v) = (map.read(cx), view.read(cx));
        let tools = [
            (Tool::Select, icons::TARGET, "Select", "1"),
            (Tool::Move, icons::GRIPPER, "Move", "2"),
            (Tool::Turn, icons::REFRESH, "Rotate", "3"),
            (Tool::Scale, icons::SCREEN_FULL, "Scale", "4"),
        ];
        let tip = |d: gpui_kit::Stateful<gpui_kit::Div>, text: String| {
            d.tooltip(move |window, cx| Tooltip::new(text.clone()).build(window, cx))
        };
        let mut bar = page::toolbar();
        for (tool, glyph, name, key) in tools {
            let on = v.tool == tool && v.placing.is_none();
            let button = page::tool(
                format!("map-tool-{name}"),
                glyph,
                Some(name.into()),
                true,
                on,
            );
            bar = bar.child(
                tip(button, format!("{name} ({key}). Hold Ctrl for steps.")).on_click(cx.listener(
                    move |this, _, _, cx| this.with_view(cx, |v, cx| v.set_tool(tool, cx)),
                )),
            );
        }
        let undo = m.session.undo_label().map(str::to_owned);
        let redo = m.session.redo_label().map(str::to_owned);
        let any = v.selected.is_some();
        let button = |id: &'static str, glyph, enabled, text: String| {
            tip(page::tool(id, glyph, None, enabled, false), text)
        };
        let label = |what: &str, of: &Option<String>, key: &str| match of {
            Some(l) => format!("{what}: {l} ({key})"),
            None => format!("Nothing to {}", what.to_lowercase()),
        };
        bar = bar
            .child(page::separator())
            .child(
                button(
                    "map-undo",
                    icons::DISCARD,
                    undo.is_some(),
                    label("Undo", &undo, "Ctrl+Z"),
                )
                .when(undo.is_some(), |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.undo(false, cx)))
                }),
            )
            .child(
                button(
                    "map-redo",
                    icons::DEBUG_RESTART,
                    redo.is_some(),
                    label("Redo", &redo, "Ctrl+Y"),
                )
                .when(redo.is_some(), |d| {
                    d.on_click(cx.listener(|this, _, _, cx| this.undo(true, cx)))
                }),
            )
            .child(page::separator())
            .child(
                button("map-copy", icons::COPY, any, "Duplicate (Ctrl+D)".into()).when(any, |d| {
                    d.on_click(
                        cx.listener(|this, _, _, cx| this.with_view(cx, |v, cx| v.duplicate(cx))),
                    )
                }),
            )
            .child(
                button("map-delete", icons::TRASH, any, "Delete (Del)".into()).when(any, |d| {
                    d.on_click(
                        cx.listener(|this, _, _, cx| this.with_view(cx, |v, cx| v.delete(cx))),
                    )
                }),
            )
            .child(
                button(
                    "map-frame",
                    icons::SEARCH,
                    true,
                    "Go to the selection, or show all (F)".into(),
                )
                .on_click(
                    cx.listener(|this, _, _, cx| this.with_view(cx, |v, cx| v.frame_selected(cx))),
                ),
            )
            .child(page::separator());
        let layers = view.clone();
        bar = bar.child(page::picker("map-layers", "Show").dropdown_menu(
            move |mut menu, _, cx| {
                for layer in Layer::ALL {
                    let shown = !layers.read(cx).hidden.contains(&layer);
                    let view = layers.clone();
                    menu = menu.item(PopupMenuItem::new(layer.name()).checked(shown).on_click(
                        move |_, _, cx| view.update(cx, |v, cx| v.toggle_layer(layer, cx)),
                    ));
                }
                menu
            },
        ));
        let dirty = !m.dirty.is_empty();
        let save = page::tool("map-save", icons::SAVE, Some("Save".into()), dirty, false);
        let text = if dirty {
            format!("Save {} (Ctrl+S)", m.dirty.join(", "))
        } else {
            "No unsaved edits".into()
        };
        let weak = cx.entity().downgrade();
        bar = bar
            .child(tip(save, text).when(dirty, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.save(cx)))
            }))
            .child(page::more("map-more").dropdown_menu(move |menu, _, _| {
                let (copy, pack) = (weak.clone(), weak.clone());
                menu.item(
                    PopupMenuItem::new("Save to a Copy…").on_click(move |_, window, cx| {
                        let _ = copy.update(cx, |this, cx| this.save_copy(window, cx));
                    }),
                )
                .item(PopupMenuItem::new("Save as Memory Card Pack…").on_click(
                    move |_, window, cx| {
                        let _ = pack.update(cx, |this, cx| this.save_pack(window, cx));
                    },
                ))
            }));
        Some(bar.into_any_element())
    }
}

/// A problem as a row that goes to what it is about.
fn problem_row(p: &Value, scene: Option<&Scene>) -> Row {
    let (glyph, color) = match p["severity"].as_str() {
        Some("error") => (icons::ERROR, Some(ERROR)),
        Some("warning") => (icons::WARNING, Some(WARNING)),
        _ => (icons::INFO, None),
    };
    let index = |key: &str| p[key].as_u64().map(|i| i as usize);
    let at = index("geoIndex")
        .map(At::Geo)
        .or(index("clutterIndex").map(At::Clutter));
    let pick = scene.and_then(|s| match (at, p["point"].as_str()) {
        (Some(at), _) => {
            let i = s.instances.iter().position(|i| i.at == at)?;
            Some(Pick::of(s, Target::Instance(i)))
        }
        (_, Some(name)) => Some(Pick::Point(name.to_owned())),
        _ => None,
    });
    Row {
        icon: glyph,
        color,
        text: p["message"].as_str().unwrap_or_default().to_owned().into(),
        detail: "".into(),
        goes: pick.map_or(Goes::Nowhere, Goes::To),
    }
}

impl Focusable for MapPage {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.open {
            Some((_, view)) => view.read(cx).focus_handle(cx),
            None => self.focus.clone(),
        }
    }
}

impl Render for MapPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .track_focus(&self.focus)
            .size_full()
            .flex()
            .flex_col()
            .text_size(px(13.));
        if !super::is_on(cx) {
            let button = page::tool(
                "map-packs",
                icons::EXTENSIONS,
                Some("Show Packs".into()),
                true,
                true,
            )
            .on_click(|_, window, cx| commands::execute("workbench.view.consoles", window, cx));
            let text = "The Map Editor pack is disabled. Enable it to edit this map.";
            return root.child(page::empty(
                icons::GLOBE,
                text,
                Some(button.into_any_element()),
            ));
        }
        let Some((_, view)) = self.open.clone() else {
            let text = match &self.problem {
                Some(p) => p.clone(),
                None => format!("Opening {}…", self.path.display()),
            };
            return root.child(page::empty(icons::GLOBE, text, None));
        };
        let sizing = self.sizing.is_some();
        let sash = parts::page_sash(
            "map-list-sash",
            true,
            sizing,
            cx.listener(|this, e: &gpui_kit::MouseDownEvent, _, cx| {
                if e.click_count == 2 {
                    this.list_width = LIST_WIDTH;
                    storage::set(LIST_KEY, LIST_WIDTH);
                } else {
                    this.sizing = Some((e.position.x.into(), this.list_width));
                }
                cx.notify();
            }),
        );
        root.children(self.toolbar(cx)).child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .when(sizing, |d| {
                    d.on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                        let Some((from, width)) = this.sizing else {
                            return;
                        };
                        if e.pressed_button != Some(MouseButton::Left) {
                            this.sizing = None;
                            storage::set(LIST_KEY, this.list_width);
                        } else {
                            let x: f32 = e.position.x.into();
                            this.list_width = (width + x - from).clamp(160., 600.);
                        }
                        cx.notify();
                    }))
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _, _, cx| {
                            this.sizing = None;
                            storage::set(LIST_KEY, this.list_width);
                            cx.notify();
                        }),
                    )
                })
                .children(self.list(cx))
                .child(sash)
                .child(div().flex_1().min_w_0().h_full().child(view))
                .children(self.inspector(window, cx)),
        )
    }
}
