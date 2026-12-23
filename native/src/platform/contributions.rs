//! Contribution points, as `web/src/platform/contributions.ts`: how a feature puts itself into the workbench.
//! - view containers: an activity-bar entry (side bar) or a panel tab, holding views;
//! - views: a pane inside a container;
//! - editor types: what an editor tab shows for a given input;
//! - status bar items;
//! - floating widgets over the editor area (the debug toolbar);
//! - text languages: highlighting and checking for a file extension (Code Designer Script).
//!
//! The workbench only renders what is registered.

use std::rc::Rc;

use gpui_kit::{AnyElement, AnyView, App, Global, SharedString, Window};

use crate::base::icons::Glyph;

/// A test on the app's state (a view shown only while a folder is open, an editor that is dirty).
pub type Predicate = Rc<dyn Fn(&App) -> bool>;
/// Something to do with the window (save an editor, focus it).
pub type WindowAction = Rc<dyn Fn(&mut Window, &mut App)>;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Location {
    Sidebar,
    Panel,
    /// The secondary side bar, on the right (the chat).
    AuxiliaryBar,
}

pub struct ViewContainer {
    pub id: &'static str,
    pub title: &'static str,
    pub icon: Glyph,
    pub location: Location,
    pub order: i32,
}

/// A button in a view's header (the Explorer's New File, Refresh, ...).
#[derive(Clone)]
pub struct ViewAction {
    pub command: &'static str,
    pub icon: Glyph,
    pub title: &'static str,
}

pub type RenderView = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;
pub type DynamicName = dyn Fn(&App) -> SharedString;
pub type StatusText = dyn Fn(&App) -> Option<SharedString>;

pub struct View {
    pub id: &'static str,
    pub container: &'static str,
    pub name: SharedString,
    pub order: i32,
    pub collapsed: bool,
    /// As tall as its content, instead of sharing the container's height with the other expanded views.
    pub fit: bool,
    /// How much of the container's height a view that fits its content may take while others share the rest.
    pub max_share: f32,
    pub actions: Vec<ViewAction>,
    pub render: RenderView,
    /// Controls before a panel's actions (the Output channel picker).
    pub title_controls: Option<RenderView>,
    /// Shown only while this holds (the Explorer's "No Folder Opened" vs the folder's tree).
    pub when: Option<Predicate>,
    /// The pane's title, when it depends on state (the open folder's name).
    pub dynamic_name: Option<Rc<DynamicName>>,
}

impl View {
    pub fn new(
        id: &'static str,
        container: &'static str,
        name: impl Into<SharedString>,
        render: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        Self {
            id,
            container,
            name: name.into(),
            order: 0,
            collapsed: false,
            fit: false,
            max_share: 0.6,
            actions: Vec::new(),
            render: Rc::new(render),
            title_controls: None,
            when: None,
            dynamic_name: None,
        }
    }

    pub fn order(mut self, order: i32) -> Self {
        self.order = order;
        self
    }

    pub fn fit(mut self) -> Self {
        self.fit = true;
        self
    }

    pub fn fit_up_to(mut self, share: f32) -> Self {
        self.max_share = share;
        self.fit()
    }

    pub fn collapsed(mut self) -> Self {
        self.collapsed = true;
        self
    }

    pub fn action(mut self, command: &'static str, icon: Glyph, title: &'static str) -> Self {
        self.actions.push(ViewAction {
            command,
            icon,
            title,
        });
        self
    }

    pub fn title_controls(
        mut self,
        render: impl Fn(&mut Window, &mut App) -> AnyElement + 'static,
    ) -> Self {
        self.title_controls = Some(Rc::new(render));
        self
    }

    pub fn when(mut self, when: impl Fn(&App) -> bool + 'static) -> Self {
        self.when = Some(Rc::new(when));
        self
    }

    pub fn dynamic_name(mut self, name: impl Fn(&App) -> SharedString + 'static) -> Self {
        self.dynamic_name = Some(Rc::new(name));
        self
    }

    pub fn name(&self, cx: &App) -> SharedString {
        self.dynamic_name
            .as_ref()
            .map(|f| f(cx))
            .unwrap_or_else(|| self.name.clone())
    }

    pub fn is_visible(&self, cx: &App) -> bool {
        self.when.as_ref().is_none_or(|w| w(cx))
    }
}

/// What an editor tab is: its type picks the editor that shows it, and type + resource identify it (opening the
/// same input again focuses the open tab).
#[derive(Clone, PartialEq, Debug)]
pub struct EditorInput {
    pub type_id: &'static str,
    pub resource: SharedString,
    pub title: SharedString,
    pub icon: Glyph,
    /// Shown dimmed after the title in tabs whose titles clash, and in Open Editors (the folder).
    pub description: Option<SharedString>,
}

/// An editor instance in a tab (shared by the tabs that show it: a split shows one editor in two groups).
#[derive(Clone)]
pub struct EditorInstance {
    pub view: AnyView,
    pub is_dirty: Option<Predicate>,
    /// Saves (Save As for an untitled file).
    pub save: Option<WindowAction>,
    pub focus: Option<WindowAction>,
}

impl EditorInstance {
    pub fn new(view: impl Into<AnyView>) -> Self {
        Self {
            view: view.into(),
            is_dirty: None,
            save: None,
            focus: None,
        }
    }
}

pub type CreateEditor = Rc<dyn Fn(&EditorInput, &mut Window, &mut App) -> EditorInstance>;

pub struct EditorType {
    pub type_id: &'static str,
    pub create: CreateEditor,
}

pub enum Alignment {
    #[allow(dead_code)]
    // Left-hand items come with the consoles' status (the web build's game and emulator).
    Left,
    Right,
}

pub struct StatusItem {
    pub id: &'static str,
    pub alignment: Alignment,
    /// Higher sits further left, on either side (as in VS Code).
    pub priority: i32,
    pub text: Rc<StatusText>,
    pub command: Option<&'static str>,
    pub tooltip: Option<&'static str>,
}

/// A widget floating over the top of the editor area, centred (VS Code's debug toolbar). It renders nothing
/// (`None`) while it has nothing to show.
pub type RenderFloating = Rc<dyn Fn(&mut Window, &mut App) -> Option<AnyElement>>;

/// A problem a checker found in a text file: 0-based line, the columns it spans, whether it is an error.
#[derive(Clone, Debug, PartialEq)]
pub struct TextProblem {
    pub line: u32,
    pub start: u32,
    pub end: u32,
    pub error: bool,
    pub message: SharedString,
}

/// Checks a file's text (from `path`, for its includes); calls back with what it found.
pub type TextCheck = Rc<
    dyn Fn(
        String,
        Option<std::path::PathBuf>,
        &mut App,
        Box<dyn FnOnce(Vec<TextProblem>, &mut App)>,
    ),
>;

/// Told a file of the language was saved: its text and where.
pub type TextSaved = Rc<dyn Fn(String, std::path::PathBuf, &mut App)>;

/// A language for files with an extension: its highlighter, and a checker run a moment after typing stops.
pub struct TextLanguage {
    pub extension: &'static str,
    /// The language's id, as the editor and status bar name it ("cds").
    pub id: &'static str,
    pub name: &'static str,
    pub highlighter: gpui_kit::component::input::InputHighlighterFactory,
    pub check: Option<TextCheck>,
    /// Run after a file of the language is saved.
    pub saved: Option<TextSaved>,
}

#[derive(Default)]
pub struct Contributions {
    pub containers: Vec<ViewContainer>,
    pub views: Vec<Rc<View>>,
    pub editor_types: Vec<EditorType>,
    pub status_items: Vec<Rc<StatusItem>>,
    pub floating: Vec<RenderFloating>,
    pub editor_bars: Vec<RenderFloating>,
    pub text_languages: Vec<Rc<TextLanguage>>,
    pub file_editors: Vec<FileEditor>,
    pub folder_editors: Vec<FileEditor>,
    pub named_editors: Vec<(&'static str, NamedEditor)>,
    pub title_actions: Vec<Rc<EditorTitleAction>>,
}

/// A button in an editor group's title bar, shown while its active editor is one `when` takes (VS Code's
/// editor/title menu: Open Preview to the Side on a Markdown file).
pub struct EditorTitleAction {
    pub command: &'static str,
    pub icon: crate::base::icons::Glyph,
    pub title: &'static str,
    pub when: Rc<dyn Fn(&EditorInput) -> bool>,
}

pub fn register_editor_title_action(cx: &mut App, action: EditorTitleAction) {
    cx.default_global::<Contributions>()
        .title_actions
        .push(Rc::new(action));
}

/// The title bar buttons for an editor.
pub fn editor_title_actions(cx: &App, input: &EditorInput) -> Vec<Rc<EditorTitleAction>> {
    cx.try_global::<Contributions>()
        .map(|c| {
            c.title_actions
                .iter()
                .filter(|a| (a.when)(input))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

/// Opens some files in an editor of their own instead of the text editor (a console workspace in its form): the
/// input for a file it takes, None for the rest.
pub type FileEditor = Rc<dyn Fn(&std::path::Path, &App) -> Option<EditorInput>>;

pub fn register_file_editor(
    cx: &mut App,
    editor: impl Fn(&std::path::Path, &App) -> Option<EditorInput> + 'static,
) {
    cx.default_global::<Contributions>()
        .file_editors
        .push(Rc::new(editor));
}

/// The editor a feature opens `path` in, if one takes it.
pub fn file_editor(cx: &App, path: &std::path::Path) -> Option<EditorInput> {
    let editors = cx.try_global::<Contributions>()?.file_editors.clone();
    editors.iter().find_map(|e| e(path, cx))
}

/// The same for folders: one that is a document of its own (a folder memory card) opens in an editor.
pub fn register_folder_editor(
    cx: &mut App,
    editor: impl Fn(&std::path::Path, &App) -> Option<EditorInput> + 'static,
) {
    cx.default_global::<Contributions>()
        .folder_editors
        .push(Rc::new(editor));
}

pub fn folder_editor(cx: &App, path: &std::path::Path) -> Option<EditorInput> {
    let editors = &cx.try_global::<Contributions>()?.folder_editors;
    editors.iter().find_map(|e| e(path, cx))
}

/// The input for a file in an editor that others name by its id.
pub type NamedEditor = Rc<dyn Fn(&std::path::Path) -> EditorInput>;

/// Makes an editor known by `id`: a console pack's `fileEditors` say which files open in it.
pub fn register_named_editor(
    cx: &mut App,
    id: &'static str,
    input: impl Fn(&std::path::Path) -> EditorInput + 'static,
) {
    cx.default_global::<Contributions>()
        .named_editors
        .push((id, Rc::new(input)));
}

pub fn named_editor(cx: &App, id: &str) -> Option<NamedEditor> {
    let editors = &cx.try_global::<Contributions>()?.named_editors;
    editors.iter().find(|e| e.0 == id).map(|e| e.1.clone())
}

impl Global for Contributions {}

pub fn register_view_container(cx: &mut App, container: ViewContainer) {
    let c = cx.default_global::<Contributions>();
    c.containers.push(container);
    c.containers.sort_by_key(|c| c.order);
}

pub fn register_view(cx: &mut App, view: View) {
    let c = cx.default_global::<Contributions>();
    c.views.push(Rc::new(view));
    c.views.sort_by_key(|v| v.order);
}

pub fn register_editor_type(
    cx: &mut App,
    type_id: &'static str,
    create: impl Fn(&EditorInput, &mut Window, &mut App) -> EditorInstance + 'static,
) {
    cx.default_global::<Contributions>()
        .editor_types
        .push(EditorType {
            type_id,
            create: Rc::new(create),
        });
}

pub fn register_status_item(cx: &mut App, item: StatusItem) {
    let c = cx.default_global::<Contributions>();
    c.status_items.push(Rc::new(item));
    c.status_items.sort_by_key(|i| -i.priority);
}

pub fn register_floating(
    cx: &mut App,
    render: impl Fn(&mut Window, &mut App) -> Option<AnyElement> + 'static,
) {
    cx.default_global::<Contributions>()
        .floating
        .push(Rc::new(render));
}

/// A bar above the editors, taking a row of its own (the docked debug toolbar); no row while it renders nothing.
pub fn register_editor_bar(
    cx: &mut App,
    render: impl Fn(&mut Window, &mut App) -> Option<AnyElement> + 'static,
) {
    cx.default_global::<Contributions>()
        .editor_bars
        .push(Rc::new(render));
}

pub fn editor_bars(cx: &App) -> Vec<RenderFloating> {
    cx.try_global::<Contributions>()
        .map(|c| c.editor_bars.clone())
        .unwrap_or_default()
}

pub fn register_text_language(cx: &mut App, language: TextLanguage) {
    cx.default_global::<Contributions>()
        .text_languages
        .push(Rc::new(language));
}

/// The language registered for a file's extension, if any.
pub fn text_language(cx: &App, path: &std::path::Path) -> Option<Rc<TextLanguage>> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    cx.try_global::<Contributions>()?
        .text_languages
        .iter()
        .find(|l| l.extension == ext)
        .cloned()
}

/// A registered language's name, by its id ("cds": "Code Designer Script").
pub fn text_language_name(cx: &App, id: &str) -> Option<&'static str> {
    cx.try_global::<Contributions>()?
        .text_languages
        .iter()
        .find(|l| l.id == id)
        .map(|l| l.name)
}

pub fn floating(cx: &App) -> Vec<RenderFloating> {
    cx.try_global::<Contributions>()
        .map(|c| c.floating.clone())
        .unwrap_or_default()
}

pub fn containers(cx: &App, location: Location) -> Vec<(&'static str, &'static str, Glyph)> {
    cx.try_global::<Contributions>()
        .map(|c| {
            c.containers
                .iter()
                .filter(|v| v.location == location)
                .map(|v| (v.id, v.title, v.icon))
                .collect()
        })
        .unwrap_or_default()
}

pub fn views(cx: &App, container: &str) -> Vec<Rc<View>> {
    cx.try_global::<Contributions>()
        .map(|c| {
            c.views
                .iter()
                .filter(|v| v.container == container && v.is_visible(cx))
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

pub fn editor_type(cx: &App, type_id: &str) -> Option<CreateEditor> {
    cx.try_global::<Contributions>()?
        .editor_types
        .iter()
        .find(|t| t.type_id == type_id)
        .map(|t| t.create.clone())
}

pub fn status_items(cx: &App) -> Vec<Rc<StatusItem>> {
    cx.try_global::<Contributions>()
        .map(|c| c.status_items.clone())
        .unwrap_or_default()
}
