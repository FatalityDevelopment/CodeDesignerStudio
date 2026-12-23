//! The workbench: VS Code's layout (title bar, activity bar, side bar, editors, panel, status bar), drawing only
//! what features registered in `platform`. Its state is one entity; features reach it through [`update`] and
//! [`read`] (the web build's `layout()` / `editorService`).

pub mod editors;
pub mod full_screen;
pub mod notifications;
pub mod page;
pub mod parts;
pub mod quick_input;
pub mod title_bar;

use std::{collections::HashMap, rc::Rc};

use gpui_kit::{
    AnyView, App, AppContext, Context, Entity, FocusHandle, Focusable, Global, InteractiveElement,
    IntoElement, MouseButton, MouseMoveEvent, ParentElement, Render, Styled, WeakEntity, Window,
    div, prelude::FluentBuilder, px,
};

use crate::{
    base::storage,
    platform::{
        commands::{self, RunCommand},
        contributions::{self, Location},
    },
    theme,
};
use editors::EditorGroup;
use quick_input::QuickInput;

pub const TITLE_BAR_HEIGHT: f32 = 35.;
pub const STATUS_BAR_HEIGHT: f32 = 22.;
pub const ACTIVITY_BAR_WIDTH: f32 = 48.;

#[derive(Clone, Copy, PartialEq)]
pub enum Sash {
    Sidebar,
    Panel,
    AuxiliaryBar,
    /// Between editor group `n` and the one to its right.
    EditorGroup(usize),
}

pub struct Workbench {
    pub focus: FocusHandle,
    pub sidebar_visible: bool,
    pub panel_visible: bool,
    pub auxiliary_bar_visible: bool,
    pub auxiliary_bar_container: &'static str,
    pub auxiliary_bar_width: f32,
    pub panel_maximized: bool,
    pub status_bar_visible: bool,
    pub sidebar_container: &'static str,
    pub panel_container: &'static str,
    pub sidebar_width: f32,
    pub panel_height: f32,
    /// Panes the user collapsed or expanded, by view id (registered defaults otherwise); remembered.
    pub collapsed: HashMap<String, bool>,
    /// Editor groups side by side; always at least one.
    pub groups: Vec<EditorGroup>,
    pub active_group: usize,
    pub quick_input: Option<QuickInput>,
    /// The view of the editor that fills the screen (`full_screen.rs`).
    pub full_screen: Option<gpui_kit::EntityId>,
    pub dragging: Option<Sash>,
    /// Where the title bar's command center was drawn last frame: the quick input opens over it, as VS Code's.
    pub command_center: Rc<std::cell::Cell<Option<gpui_kit::Bounds<gpui_kit::Pixels>>>>,
    /// Where the editor area was drawn last frame: the sashes between its groups measure from it.
    pub editor_area: Rc<std::cell::Cell<Option<gpui_kit::Bounds<gpui_kit::Pixels>>>>,
    pub menu_bar: Entity<title_bar::MenuBar>,
    /// Views features render, each in its own entity (see [`Host`]), by key.
    hosts: HashMap<String, AnyView>,
}

/// Hosts a feature's render function as its own view. Views are drawn after the workbench's own render returns,
/// so a feature's view can read the workbench (Open Editors lists its tabs) without reading it mid-update.
pub struct Host {
    render: contributions::RenderView,
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        (self.render)(window, cx)
    }
}

struct Handle(WeakEntity<Workbench>);
impl Global for Handle {}

/// Updates the workbench, when it exists.
pub fn update<R>(
    cx: &mut App,
    f: impl FnOnce(&mut Workbench, &mut Context<Workbench>) -> R,
) -> Option<R> {
    let handle = cx.try_global::<Handle>()?.0.clone();
    handle.update(cx, f).ok()
}

pub fn read<R>(cx: &App, f: impl FnOnce(&Workbench, &App) -> R) -> Option<R> {
    let handle = cx.try_global::<Handle>()?.0.upgrade()?;
    Some(f(handle.read(cx), cx))
}

impl Workbench {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let handle = cx.entity().downgrade();
        cx.set_global(Handle(handle));
        // The remembered containers, when they still exist; else the first of each.
        let pick = |key: &str, location, cx: &App| {
            let containers = contributions::containers(cx, location);
            storage::get_string(key)
                .and_then(|id| containers.iter().find(|c| c.0 == id).map(|c| c.0))
                .or_else(|| containers.first().map(|c| c.0))
                .unwrap_or("")
        };
        let sidebar_container = pick("layout.sideBarContainer", Location::Sidebar, cx);
        let panel_container = pick("layout.panelContainer", Location::Panel, cx);
        let auxiliary_bar_container =
            pick("layout.auxiliaryBarContainer", Location::AuxiliaryBar, cx);
        let menu_bar = title_bar::MenuBar::new(window, cx);
        Self {
            focus: cx.focus_handle(),
            sidebar_visible: storage::get_bool("layout.sideBarVisible", true),
            panel_visible: storage::get_bool("layout.panelVisible", true),
            auxiliary_bar_visible: storage::get_bool("layout.auxiliaryBarVisible", false),
            auxiliary_bar_container,
            auxiliary_bar_width: storage::get_f32("layout.auxiliaryBarWidth", 380.),
            panel_maximized: false,
            status_bar_visible: crate::platform::configuration::get_bool(
                cx,
                "workbench.statusBar.visible",
            ),
            sidebar_container,
            panel_container,
            sidebar_width: storage::get_f32("layout.sideBarWidth", 300.),
            panel_height: storage::get_f32("layout.panelHeight", 250.),
            collapsed: storage::get("layout.collapsedPanes")
                .and_then(|v| serde_json::from_value(v).ok())
                .unwrap_or_default(),
            groups: vec![EditorGroup::default()],
            active_group: 0,
            quick_input: None,
            full_screen: None,
            dragging: None,
            editor_area: Rc::default(),
            menu_bar,
            hosts: HashMap::new(),
            command_center: Rc::new(std::cell::Cell::new(None)),
        }
    }

    /// Writes the layout to per-user storage (as `updateLayout` does in the web build).
    pub fn save_layout(&self) {
        storage::set_all([
            ("layout.sideBarVisible", self.sidebar_visible.into()),
            ("layout.panelVisible", self.panel_visible.into()),
            (
                "layout.auxiliaryBarVisible",
                self.auxiliary_bar_visible.into(),
            ),
            (
                "layout.auxiliaryBarContainer",
                self.auxiliary_bar_container.into(),
            ),
            (
                "layout.auxiliaryBarWidth",
                f64::from(self.auxiliary_bar_width).into(),
            ),
            ("layout.sideBarContainer", self.sidebar_container.into()),
            ("layout.panelContainer", self.panel_container.into()),
            ("layout.sideBarWidth", f64::from(self.sidebar_width).into()),
            ("layout.panelHeight", f64::from(self.panel_height).into()),
            ("layout.collapsedPanes", serde_json::json!(self.collapsed)),
        ]);
    }

    pub fn show_sidebar_container(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.sidebar_container = id;
        self.sidebar_visible = true;
        self.save_layout();
        cx.notify();
    }

    pub fn show_auxiliary_container(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.auxiliary_bar_container = id;
        self.auxiliary_bar_visible = true;
        self.save_layout();
        cx.notify();
    }

    pub fn show_panel_container(&mut self, id: &'static str, cx: &mut Context<Self>) {
        self.panel_container = id;
        self.panel_visible = true;
        self.save_layout();
        cx.notify();
    }

    /// The view that draws `render`, created once per key.
    pub fn host(
        &mut self,
        key: &str,
        render: contributions::RenderView,
        cx: &mut Context<Self>,
    ) -> AnyView {
        if let Some(view) = self.hosts.get(key) {
            return view.clone();
        }
        let view: AnyView = cx.new(|_| Host { render }).into();
        self.hosts.insert(key.to_owned(), view.clone());
        view
    }

    pub fn is_collapsed(&self, view: &contributions::View) -> bool {
        self.collapsed
            .get(view.id)
            .copied()
            .unwrap_or(view.collapsed)
    }

    /// Moves the sash right of group `i` to `x`: the two groups beside it share their width anew, the others keep
    /// theirs; neither gets narrower than 120px (VS Code's editor minimum is about that).
    fn resize_groups(&mut self, i: usize, x: f32) {
        let Some(area) = self.editor_area.get() else {
            return;
        };
        if i + 1 >= self.groups.len() {
            return;
        }
        let sizes: Vec<f32> = self.groups.iter().map(|g| g.size).collect();
        let (left, right) = split_at(
            &sizes,
            i,
            f32::from(area.origin.x),
            f32::from(area.size.width),
            x,
        );
        self.groups[i].size = left;
        self.groups[i + 1].size = right;
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(sash) = self.dragging else { return };
        if event.pressed_button != Some(MouseButton::Left) {
            self.dragging = None;
            self.save_layout();
            cx.notify();
            return;
        }
        match sash {
            Sash::Sidebar => {
                let x = f32::from(event.position.x) - ACTIVITY_BAR_WIDTH;
                self.sidebar_width = x.clamp(170., 800.);
            }
            Sash::AuxiliaryBar => {
                let width = f32::from(window.viewport_size().width);
                self.auxiliary_bar_width = (width - f32::from(event.position.x)).clamp(220., 900.);
            }
            Sash::Panel => {
                let height = f32::from(window.viewport_size().height);
                let h = height - STATUS_BAR_HEIGHT - f32::from(event.position.y);
                self.panel_height = h.clamp(77., height - 200.);
                self.panel_maximized = false;
            }
            Sash::EditorGroup(i) => self.resize_groups(i, f32::from(event.position.x)),
        }
        cx.notify();
    }
}

impl Focusable for Workbench {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Workbench {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(full_screen) = full_screen::render(self, window, cx) {
            return full_screen;
        }
        let dragging = self.dragging;
        let mut main = div().flex_1().flex().flex_col().min_w_0().min_h_0();
        if !(self.panel_visible && self.panel_maximized) {
            for bar in contributions::editor_bars(cx) {
                main = main.children(bar(window, cx));
            }
            main = main.child(parts::editor_area(self, window, cx));
        }
        if self.panel_visible {
            if !self.panel_maximized {
                main = main.child(parts::sash(Sash::Panel, dragging, cx));
            }
            main = main.child(parts::panel(self, window, cx));
        }

        let mut body = div()
            .flex_1()
            .flex()
            .min_h_0()
            .child(parts::activity_bar(self, cx));
        if self.sidebar_visible {
            body = body
                .child(parts::sidebar(self, Location::Sidebar, window, cx))
                .child(parts::sash(Sash::Sidebar, dragging, cx));
        }
        body = body.child(main);
        if self.auxiliary_bar_visible && !self.auxiliary_bar_container.is_empty() {
            body = body
                .child(parts::sash(Sash::AuxiliaryBar, dragging, cx))
                .child(parts::sidebar(self, Location::AuxiliaryBar, window, cx));
        }

        div()
            .id("workbench")
            .key_context("Workbench")
            .track_focus(&self.focus)
            .on_action(cx.listener(|_, action: &RunCommand, window, cx| {
                commands::execute_with(action.id.clone(), action.arg.clone(), window, cx);
            }))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    if this.dragging.take().is_some() {
                        this.save_layout();
                        cx.notify();
                    }
                }),
            )
            .when(
                matches!(
                    dragging,
                    Some(Sash::Sidebar | Sash::AuxiliaryBar | Sash::EditorGroup(_))
                ),
                |d| d.cursor_col_resize(),
            )
            .when(dragging == Some(Sash::Panel), |d| d.cursor_row_resize())
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::editor_bg())
            .text_color(theme::foreground())
            .font_family(theme::UI_FONT)
            .text_size(px(13.))
            .child(title_bar::render(self, window, cx))
            .child(body)
            .when(self.status_bar_visible, |d| {
                d.child(self.host(
                    "status-bar",
                    Rc::new(|_, cx| parts::status_bar(cx).into_any_element()),
                    cx,
                ))
            })
            .children(floating(window, cx))
            .children(notifications::render(self.status_bar_visible, cx))
            .when_some(self.quick_input.as_ref(), |d, q| {
                d.child(q.render(self.command_center.get(), window, cx))
            })
            .into_any_element()
    }
}

/// The features' floating widgets (the debug toolbar), centred under the title bar, over the editor area.
fn floating(window: &mut Window, cx: &mut App) -> Option<gpui_kit::AnyElement> {
    let widgets: Vec<_> = crate::platform::contributions::floating(cx)
        .into_iter()
        .filter_map(|render| render(window, cx))
        .collect();
    (!widgets.is_empty()).then(|| {
        div()
            .absolute()
            .top(px(TITLE_BAR_HEIGHT))
            .left_0()
            .right_0()
            .flex()
            .justify_center()
            .gap(px(8.))
            .children(widgets)
            .into_any_element()
    })
}

/// Opens the workbench window; `on_ready` runs once it is open (the startup editor).
pub fn open_window(cx: &mut App, on_ready: impl FnOnce(&mut Window, &mut App) + 'static) {
    use gpui_kit::{Bounds, TaskExt, TitlebarOptions, WindowBounds, WindowOptions, size};
    let bounds = Bounds::centered(None, size(px(1280.), px(800.)), cx);
    gpui_kit::open_window(
        WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("Code Designer Studio".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            ..Default::default()
        },
        cx,
        |window, cx| {
            let view = cx.new(|cx| Workbench::new(window, cx));
            let focus = view.read(cx).focus.clone();
            focus.focus(window, cx);
            window.defer(cx, on_ready);
            // Closed from outside its own buttons (the taskbar, Alt+F4 in Windows' menu): the same questions.
            window.on_window_should_close(cx, |window, cx| {
                window.defer(cx, editors::close_window);
                false
            });
            view
        },
    )
    .detach_and_log_err(cx);
}

/// The new sizes of groups `i` and `i + 1` (of `sizes`, laid out across `width` px from `left`) with the sash
/// between them at `x`, each at least 120px wide (half their width, when they have less).
fn split_at(sizes: &[f32], i: usize, left: f32, width: f32, x: f32) -> (f32, f32) {
    let total: f32 = sizes.iter().sum();
    let start = left + sizes[..i].iter().sum::<f32>() / total * width;
    let pair = sizes[i] + sizes[i + 1];
    let pair_px = pair / total * width;
    let min = 120f32.min(pair_px / 2.);
    let at = (x - start).clamp(min, pair_px - min);
    let l = pair * at / pair_px;
    (l, pair - l)
}

#[cfg(test)]
mod tests {
    use super::split_at;

    #[test]
    fn the_sash_between_groups_shares_their_width_and_keeps_a_minimum() {
        // Two equal groups across 1000px from x=100: the sash dragged to x=800 gives 700px and 300px.
        let (l, r) = split_at(&[1., 1.], 0, 100., 1000., 800.);
        assert!((l - 1.4).abs() < 1e-5 && (r - 0.6).abs() < 1e-5);
        // Past the edge, the right group keeps 120px.
        let (l, r) = split_at(&[1., 1.], 0, 100., 1000., 2000.);
        assert!((r * 500. - 120.).abs() < 1e-3 && (l + r - 2.).abs() < 1e-5);
        // The middle sash of three leaves the first group alone.
        let (l, r) = split_at(&[1., 1., 1.], 1, 0., 900., 450.);
        assert!((l - 0.5).abs() < 1e-5 && (r - 1.5).abs() < 1e-5);
    }
}
