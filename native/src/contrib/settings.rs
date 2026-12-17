//! Settings (`web/src/contrib/settings/*`): the workbench's own settings with VS Code's keys and defaults, the
//! Settings editor (search, table of contents, a control per setting), Open User Settings (JSON), and applying
//! the settings this workbench honours.

use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use gpui_kit::{
    App, AppContext, ClickEvent, Context, Entity, Focusable, InteractiveElement, IntoElement,
    ParentElement, PathPromptOptions, Render, Rgba, SharedString, StatefulInteractiveElement,
    Styled, Subscription, Window,
    component::{
        Sizable,
        button::Button,
        color_picker::{ColorPicker, ColorPickerEvent, ColorPickerState},
        input::{Input, InputEvent, InputState},
        menu::{DropdownMenu, PopupMenuItem},
    },
    div,
    prelude::FluentBuilder,
    px, relative, rgb,
};
use serde_json::{Value, json};

use crate::{
    base::icons,
    platform::{
        code_colors,
        commands::{self, Command},
        configuration::{self, Browse, Configuration, Kind, Section, Setting},
        contributions::{self, EditorInput, EditorInstance},
        keybindings,
        menus::{self, MenuEntry},
    },
    theme,
    workbench::{editors, parts},
};

pub const SETTINGS_EDITOR: &str = "workbench.editor.settings";

// ── The workbench's settings (`coreSettings.ts`) ─────────────────────────────

fn number(min: Option<f64>, max: Option<f64>) -> Kind {
    Kind::Number {
        min,
        max,
        integer: false,
    }
}

fn integer(min: Option<f64>, max: Option<f64>) -> Kind {
    Kind::Number {
        min,
        max,
        integer: true,
    }
}

fn register_core_settings(cx: &mut App) {
    configuration::register(
        cx,
        Section {
            parent: None,
            id: "editor",
            title: "Text Editor",
            order: 10,
            settings: vec![
                Setting::new(
                    "editor.fontSize",
                    number(Some(6.), Some(100.)),
                    json!(14),
                    "Controls the font size in pixels.",
                )
                .order(1)
                .common(),
                Setting::new(
                    "editor.fontFamily",
                    Kind::String,
                    json!("Consolas, 'Courier New', monospace"),
                    "Controls the font family.",
                )
                .order(2)
                .common(),
                Setting::new(
                    "editor.tabSize",
                    integer(Some(1.), Some(16.)),
                    json!(4),
                    "The number of spaces a tab is equal to.",
                )
                .order(5)
                .common(),
                Setting::new(
                    "editor.wordWrap",
                    Kind::Enum(vec![
                        ("off", Some("Lines will never wrap.")),
                        ("on", Some("Lines will wrap at the viewport width.")),
                    ]),
                    json!("off"),
                    "Controls how lines should wrap.",
                )
                .order(8)
                .common(),
                Setting::new(
                    "editor.lineNumbers",
                    Kind::Enum(vec![("off", None), ("on", None)]),
                    json!("on"),
                    "Controls the display of line numbers.",
                )
                .order(10),
                Setting::new(
                    "editor.folding",
                    Kind::Boolean,
                    json!(true),
                    "Controls whether the editor has code folding enabled.",
                )
                .order(22),
            ],
        },
    );
    configuration::register(
        cx,
        Section {
            parent: None,
            id: "workbench",
            title: "Workbench",
            order: 20,
            settings: vec![
                Setting::new(
                    "workbench.startupEditor",
                    Kind::Enum(vec![("none", Some("Start without an editor.")), ("welcomePage", Some("Open the Welcome page when no editors were open."))]),
                    json!("welcomePage"),
                    "Controls which editor is shown at startup, if none are restored from the previous session.",
                )
                .order(1),
                Setting::new(
                    "workbench.editor.enablePreview",
                    Kind::Boolean,
                    json!(true),
                    "Controls whether opened editors show as preview editors (italic tab), which are replaced by the next one opened until kept open.",
                )
                .order(2)
                .common(),
                Setting::new("workbench.statusBar.visible", Kind::Boolean, json!(true), "Controls the visibility of the status bar.").order(4),
            ],
        },
    );
    configuration::register(
        cx,
        Section {
            parent: None,
            id: "files",
            title: "Files",
            order: 30,
            settings: vec![
                Setting::new(
                    "files.exclude",
                    Kind::Json,
                    json!([".git", "node_modules", ".vs"]),
                    "Folder and file names the Explorer and quick open leave out.",
                )
                .order(3),
            ],
        },
    );
    configuration::register(
        cx,
        Section {
            parent: None,
            id: "terminal",
            title: "Terminal",
            order: 40,
            settings: vec![
                Setting::new("terminal.integrated.fontSize", number(Some(6.), Some(100.)), json!(14), "Controls the font size in pixels of the terminal.").order(1).common(),
                Setting::new(
                    "terminal.integrated.defaultProfile.windows",
                    Kind::String,
                    json!(""),
                    "The terminal profile to use by default (its name, e.g. PowerShell, Command Prompt, Git Bash). Empty uses the first one found.",
                )
                .order(6),
            ],
        },
    );
}

/// Applies a changed setting to what shows it (the editor font, the status bar).
fn apply(key: &str, cx: &mut App) {
    use gpui_kit::component::Theme;
    match key {
        "editor.fontSize" => {
            let size = configuration::get_f64(cx, key).clamp(6., 100.) as f32;
            Theme::global_mut(cx).mono_font_size = px(size);
        }
        "editor.fontFamily" => {
            let family = configuration::get_string(cx, key);
            let first = family
                .split(',')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches(['\'', '"'])
                .to_owned();
            if !first.is_empty() {
                Theme::global_mut(cx).mono_font_family = first.into();
            }
        }
        "workbench.statusBar.visible" => {
            let visible = configuration::get_bool(cx, key);
            crate::workbench::update(cx, |wb, cx| {
                wb.status_bar_visible = visible;
                cx.notify();
            });
        }
        _ => {}
    }
    cx.refresh_windows();
}

// ── The Settings editor ──────────────────────────────────────────────────────

/// VS Code's checkbox (`checkbox.background` #313131, `checkbox.border` #3c3c3c, a check codicon when on).
fn checkbox(
    id: SharedString,
    checked: bool,
    on_change: impl Fn(bool, &mut App) + 'static,
) -> impl IntoElement {
    div()
        .id(id)
        .mt(px(1.))
        .size(px(18.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(3.))
        .bg(theme::input_bg())
        .border_1()
        .border_color(theme::input_border())
        .hover(|s| s.border_color(theme::focus_border()))
        .when(checked, |d| {
            d.child(crate::base::icons::icon(icons::CHECK, px(16.)))
        })
        .on_click(move |_, _, cx| on_change(!checked, cx))
}

pub struct SettingsEditor {
    search: Entity<InputState>,
    /// The table of contents entry shown (with the sections under it); None is every section.
    section: Option<&'static str>,
    /// Table of contents entries folded to hide the sections under them.
    collapsed: HashSet<&'static str>,
    inputs: HashMap<&'static str, (Entity<InputState>, Subscription)>,
    /// The colour picker of each colour setting, kept in step with settings.json as the inputs are.
    pickers: HashMap<&'static str, (Entity<ColorPickerState>, Subscription)>,
    _search_subscription: Subscription,
}

impl SettingsEditor {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search settings"));
        let sub = cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify());
        Self {
            search,
            section: None,
            collapsed: HashSet::new(),
            inputs: HashMap::new(),
            pickers: HashMap::new(),
            _search_subscription: sub,
        }
    }

    /// The text field for a string or number setting, created once and kept in step with settings.json.
    fn input(
        &mut self,
        setting: &Setting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        let current = match configuration::get(cx, setting.key) {
            Value::String(s) => s,
            v => v.to_string(),
        };
        if let Some((state, _)) = self.inputs.get(setting.key) {
            let state = state.clone();
            if !state.read(cx).focus_handle(cx).is_focused(window)
                && state.read(cx).value() != current.as_str()
            {
                state.update(cx, |s, cx| s.set_value(current, window, cx));
            }
            return state;
        }
        let state = cx.new(|cx| InputState::new(window, cx).default_value(current));
        let key = setting.key;
        let kind = setting.kind.clone();
        let sub = cx.subscribe(&state, move |_, state, event: &InputEvent, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let text = state.read(cx).value().to_string();
            let value = match &kind {
                Kind::Number { min, max, integer } => {
                    let Ok(n) = text.trim().parse::<f64>() else {
                        return;
                    };
                    if min.is_some_and(|m| n < m)
                        || max.is_some_and(|m| n > m)
                        || (*integer && n.fract() != 0.)
                    {
                        return;
                    }
                    if *integer { json!(n as i64) } else { json!(n) }
                }
                _ => json!(text),
            };
            configuration::update(cx, key, value);
        });
        self.inputs.insert(key, (state.clone(), sub));
        state
    }

    /// The colour picker for a colour setting: the colour now (the default while the text is not one), and a pick
    /// writes it as #rrggbb.
    fn picker(
        &mut self,
        key: &'static str,
        now: Rgba,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<ColorPickerState> {
        if let Some((state, _)) = self.pickers.get(key) {
            let state = state.clone();
            let shown = state.read(cx).value().map(|c| hex(c.into()));
            if !state.read(cx).is_open() && shown.as_deref() != Some(hex(now).as_str()) {
                state.update(cx, |s, cx| s.set_value(now, window, cx));
            }
            return state;
        }
        let state = cx.new(|cx| ColorPickerState::new(window, cx).default_value(now));
        let sub = cx.subscribe(&state, move |_, _, event: &ColorPickerEvent, cx| {
            let ColorPickerEvent::Change(Some(colour)) = event else {
                return;
            };
            let text = hex((*colour).into());
            if configuration::get(cx, key).as_str() != Some(text.as_str()) {
                configuration::update(cx, key, json!(text));
            }
        });
        self.pickers.insert(key, (state.clone(), sub));
        state
    }

    fn render_setting(
        &mut self,
        setting: &Setting,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let modified = configuration::is_modified(cx, setting.key);
        let key = setting.key;
        let value = configuration::get(cx, key);
        let title = div()
            .flex()
            .gap(px(4.))
            .child(div().child(format!("{}:", setting.category())))
            .child(
                div()
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(setting.title()),
            )
            .when(modified, |d| {
                d.child(
                    div()
                        .id(SharedString::from(format!("reset-{key}")))
                        .ml(px(8.))
                        .text_size(px(12.))
                        .text_color(theme::text_link())
                        .hover(|s| s.underline())
                        .child("Reset")
                        .on_click(move |_, _, cx| {
                            if let Some(s) = configuration::find(cx, key) {
                                configuration::update(cx, key, s.default);
                            }
                        }),
                )
            });
        let description = div()
            .text_color(theme::description_foreground())
            .line_height(relative(1.4))
            .child(setting.description);
        let control = match &setting.kind {
            Kind::Boolean => div()
                .flex()
                .items_start()
                .gap(px(8.))
                .child(checkbox(
                    SharedString::from(format!("setting-{key}")),
                    value.as_bool().unwrap_or(false),
                    move |checked, cx| configuration::update(cx, key, json!(checked)),
                ))
                .child(description)
                .into_any_element(),
            Kind::Enum(values) => {
                let current = value.as_str().unwrap_or("").to_owned();
                let values = values.clone();
                let detail = values
                    .iter()
                    .find(|(v, _)| *v == current)
                    .and_then(|(_, d)| *d);
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(description)
                    .child(
                        div().w(px(240.)).child(
                            Button::new(SharedString::from(format!("setting-{key}")))
                                .label(current.clone())
                                .dropdown_caret(true)
                                .outline()
                                .small()
                                .w_full()
                                .bg(theme::dropdown_bg())
                                .border_color(theme::dropdown_border())
                                .rounded(px(2.))
                                .dropdown_menu(move |mut menu, _, cx| {
                                    let current = configuration::get(cx, key);
                                    for (v, _) in &values {
                                        let v = *v;
                                        menu = menu.item(
                                            PopupMenuItem::new(v)
                                                .checked(current.as_str() == Some(v))
                                                .on_click(move |_, _, cx| {
                                                    configuration::update(cx, key, json!(v))
                                                }),
                                        );
                                    }
                                    menu
                                }),
                        ),
                    )
                    .when_some(detail, |d, text| {
                        d.child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme::description_foreground())
                                .child(text),
                        )
                    })
                    .into_any_element()
            }
            Kind::String | Kind::Number { .. } => {
                let state = self.input(setting, window, cx);
                // A colour (its default is one): a swatch of the colour now that opens a picker (a palette,
                // sliders and the hex), outlined in red while the text is not a colour (the default is used
                // meanwhile).
                let swatch = setting
                    .default
                    .as_str()
                    .and_then(code_colors::parse_colour)
                    .map(|default| {
                        let now = value.as_str().and_then(code_colors::parse_colour);
                        let picker = self.picker(key, now.unwrap_or(default), window, cx);
                        div()
                            .flex_none()
                            .rounded(px(3.))
                            .border_1()
                            .border_color(if now.is_some() {
                                theme::input_border()
                            } else {
                                rgb(0xf48771)
                            })
                            .child(
                                ColorPicker::new(&picker)
                                    .small()
                                    .featured_colors(palette(default)),
                            )
                    });
                // A path: Browse… picks it with the system's file dialog, as the web build's.
                let browse = setting.browse.map(|what| {
                    Button::new(SharedString::from(format!("browse-{key}")))
                        .label("Browse…")
                        .small()
                        .outline()
                        .rounded(px(2.))
                        .on_click(move |_, window, cx| browse_for(key, what, window, cx))
                });
                div()
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(description)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .children(swatch)
                            .child(div().w(px(320.)).child(Input::new(&state).small()))
                            .children(browse),
                    )
                    .into_any_element()
            }
            Kind::Json => div()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(description)
                .child(
                    div()
                        .id(SharedString::from(format!("json-{key}")))
                        .text_color(theme::text_link())
                        .hover(|s| s.underline())
                        .child("Edit in settings.json")
                        .on_click(|_, window, cx| {
                            commands::execute("workbench.action.openSettingsJson", window, cx)
                        }),
                )
                .into_any_element(),
        };
        div()
            .relative()
            .pl(px(14.))
            .pr(px(20.))
            .py(px(12.))
            .flex()
            .flex_col()
            .gap(px(6.))
            .when(modified, |d| {
                d.child(
                    div()
                        .absolute()
                        .left(px(4.))
                        .top(px(12.))
                        .bottom(px(12.))
                        .w(px(2.))
                        .bg(theme::focus_border()),
                )
            })
            .child(title)
            .child(control)
    }
}

/// A table of contents entry: a section, where it sits, and its heading.
struct TocRow {
    id: &'static str,
    title: &'static str,
    settings: Vec<Setting>,
    depth: usize,
    heading: String,
}

impl Render for SettingsEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value().to_lowercase();
        // The sections in table of contents order: id, title, settings, depth, and the path to it ("Emulators ›
        // PlayStation 2 › Online") for its heading.
        let rows: Vec<TocRow> = cx
            .try_global::<Configuration>()
            .map(|c| {
                let mut path: Vec<&'static str> = Vec::new();
                configuration::section_tree(&c.sections)
                    .into_iter()
                    .map(|(i, depth)| {
                        let s = &c.sections[i];
                        path.truncate(depth);
                        path.push(s.title);
                        TocRow {
                            id: s.id,
                            title: s.title,
                            settings: s.settings.clone(),
                            depth,
                            heading: path.join(" › "),
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        let error = cx
            .try_global::<Configuration>()
            .and_then(|c| c.error.clone());

        let matches = |s: &Setting| {
            query.is_empty()
                || s.key.to_lowercase().contains(&query)
                || s.title().to_lowercase().contains(&query)
                || s.description.to_lowercase().contains(&query)
        };
        let section_list = |row: &TocRow| {
            let mut list: Vec<Setting> = row
                .settings
                .iter()
                .filter(|s| matches(s))
                .cloned()
                .collect();
            list.sort_by_key(|s| s.order);
            list
        };
        let mut shown: Vec<(String, Vec<Setting>)> = Vec::new();
        match self.section {
            Some("commonlyUsed") => {
                let common: Vec<Setting> = rows
                    .iter()
                    .flat_map(|r| r.settings.iter())
                    .filter(|s| s.common && matches(s))
                    .cloned()
                    .collect();
                shown.push(("Commonly Used".into(), common));
            }
            // A section and every section under it.
            Some(id) => {
                if let Some(at) = rows.iter().position(|r| r.id == id) {
                    let depth = rows[at].depth;
                    for (k, row) in rows[at..].iter().enumerate() {
                        if k > 0 && row.depth <= depth {
                            break;
                        }
                        let list = section_list(row);
                        if !list.is_empty() {
                            shown.push((row.heading.clone(), list));
                        }
                    }
                }
            }
            None => {
                for row in &rows {
                    let list = section_list(row);
                    if !list.is_empty() {
                        shown.push((row.heading.clone(), list));
                    }
                }
            }
        }
        let count: usize = shown.iter().map(|(_, l)| l.len()).sum();

        let toc_entry = |id: Option<&'static str>,
                         title: &'static str,
                         selected: bool,
                         depth: usize,
                         fold: Option<bool>,
                         cx: &mut Context<Self>| {
            parts::list_row(
                SharedString::from(format!("toc-{}", id.unwrap_or("all"))),
                selected,
                false,
            )
            .pl(px(4. + 14. * depth as f32))
            .gap(px(2.))
            // A section with sections under it folds; the others line up with it.
            .child(match (fold, id) {
                (Some(folded), Some(id)) => div()
                    .id(SharedString::from(format!("toc-fold-{id}")))
                    .flex_none()
                    .child(
                        crate::base::icons::icon(
                            if folded {
                                icons::CHEVRON_RIGHT
                            } else {
                                icons::CHEVRON_DOWN
                            },
                            px(16.),
                        )
                        .text_color(theme::foreground()),
                    )
                    .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                        cx.stop_propagation();
                        if !this.collapsed.remove(id) {
                            this.collapsed.insert(id);
                        }
                        cx.notify();
                    }))
                    .into_any_element(),
                _ => div().w(px(16.)).flex_none().into_any_element(),
            })
            .child(title)
            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                this.section = id;
                cx.notify();
            }))
        };
        let mut toc = vec![
            toc_entry(None, "All Settings", self.section.is_none(), 0, None, cx),
            toc_entry(
                Some("commonlyUsed"),
                "Commonly Used",
                self.section == Some("commonlyUsed"),
                0,
                None,
                cx,
            ),
        ];
        // Sections under a folded one are left out.
        let mut hidden_below: Option<usize> = None;
        for (k, row) in rows.iter().enumerate() {
            if let Some(d) = hidden_below {
                if row.depth > d {
                    continue;
                }
                hidden_below = None;
            }
            let has_children = rows.get(k + 1).is_some_and(|next| next.depth > row.depth);
            let folded = self.collapsed.contains(row.id);
            if has_children && folded {
                hidden_below = Some(row.depth);
            }
            toc.push(toc_entry(
                Some(row.id),
                row.title,
                self.section == Some(row.id),
                row.depth,
                has_children.then_some(folded),
                cx,
            ));
        }
        let mut list = div().flex().flex_col();
        for (title, settings) in shown {
            list = list.child(
                div()
                    .pl(px(14.))
                    .pt(px(16.))
                    .pb(px(4.))
                    .text_size(px(20.))
                    .font_weight(gpui_kit::FontWeight::SEMIBOLD)
                    .child(title),
            );
            for s in settings {
                list = list.child(self.render_setting(&s, window, cx));
            }
        }

        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(20.))
                    .pt(px(12.))
                    .pb(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(div().flex_1().child(Input::new(&self.search)))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme::description_foreground())
                            .child(format!("{count} Settings")),
                    )
                    .child(
                        parts::action_button("open-settings-json", icons::GO_TO_FILE)
                            .tooltip(parts::command_tooltip(
                                "Open Settings (JSON)",
                                "workbench.action.openSettingsJson",
                            ))
                            .on_click(|_, window, cx| {
                                commands::execute("workbench.action.openSettingsJson", window, cx)
                            }),
                    ),
            )
            .when_some(error, |d, e| {
                d.child(
                    div()
                        .px(px(20.))
                        .pb(px(6.))
                        .text_color(rgb_error())
                        .child(e),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .border_t_1()
                    .border_color(theme::widget_border())
                    .child(
                        div()
                            .id("settings-toc")
                            .w(px(200.))
                            .flex_shrink_0()
                            .py(px(8.))
                            .overflow_y_scroll()
                            .children(toc),
                    )
                    .child(
                        div()
                            .id("settings-list")
                            .flex_1()
                            .min_w_0()
                            .overflow_y_scroll()
                            .pb(px(40.))
                            .child(list),
                    ),
            )
    }
}

/// A colour as settings.json keeps it: `#rrggbb`.
fn hex(c: Rgba) -> String {
    let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u8;
    format!("#{:02x}{:02x}{:02x}", byte(c.r), byte(c.g), byte(c.b))
}

/// The colour picker's palette row: the setting's default first, then the Dark Modern theme's syntax colours.
fn palette(default: Rgba) -> Vec<gpui_kit::Hsla> {
    std::iter::once(default)
        .chain(
            [
                0x569cd6, 0x4ec9b0, 0xce9178, 0xdcdcaa, 0x9cdcfe, 0xc586c0, 0xb5cea8, 0x6a9955,
                0xd16969, 0xd7ba7d, 0xcccccc,
            ]
            .into_iter()
            .map(rgb),
        )
        .map(Into::into)
        .collect()
}

/// Asks for a file or folder (the system's dialog opens where it was last; its button says Select) and writes it
/// to the path setting `key`.
fn browse_for(key: &'static str, what: Browse, window: &mut Window, cx: &mut App) {
    let answer = crate::platform::dialogs::prompt_for_paths(
        cx,
        PathPromptOptions {
            files: what == Browse::File,
            directories: what == Browse::Folder,
            multiple: false,
            prompt: Some("Select".into()),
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
            let _ = cx
                .update(|_, cx| configuration::update(cx, key, json!(path.display().to_string())));
        })
        .detach();
}

fn rgb_error() -> gpui_kit::Rgba {
    gpui_kit::rgb(0xf85149)
}

// ── Keyboard Shortcuts (`keybindingsEditor.tsx`, read-only as there) ───────────

pub const KEYBINDINGS_EDITOR: &str = "workbench.keybindings";

pub struct KeybindingsEditor {
    search: Entity<InputState>,
    _subscription: Subscription,
}

impl Render for KeybindingsEditor {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let query = self.search.read(cx).value().to_lowercase();
        let keys = cx
            .try_global::<keybindings::Keys>()
            .map(|k| k.by_command.clone())
            .unwrap_or_default();
        let mut rows: Vec<(SharedString, Vec<String>, SharedString)> = commands::all(cx)
            .into_iter()
            .filter(|c| !c.hidden)
            .map(|c| {
                (
                    c.label(),
                    keys.get(&c.id)
                        .cloned()
                        .unwrap_or_default()
                        .iter()
                        .map(|k| keybindings::format(k))
                        .collect::<Vec<String>>(),
                    c.id.clone(),
                )
            })
            .filter(|(label, k, id)| {
                query.is_empty()
                    || format!("{label} {id} {}", k.join(" "))
                        .to_lowercase()
                        .contains(&query)
            })
            .collect();
        rows.sort_by(|a, b| a.0.cmp(&b.0));
        let header = div()
            .h(px(28.))
            .flex()
            .items_center()
            .px(px(20.))
            .text_color(theme::description_foreground())
            .font_weight(gpui_kit::FontWeight::SEMIBOLD)
            .border_b_1()
            .border_color(theme::widget_border())
            .child(div().w(relative(0.4)).child("Command"))
            .child(div().w(relative(0.25)).child("Keybinding"))
            .child(div().flex_1().child("Command ID"));
        div()
            .size_full()
            .flex()
            .flex_col()
            .child(
                div()
                    .px(px(20.))
                    .pt(px(12.))
                    .pb(px(8.))
                    .child(Input::new(&self.search)),
            )
            .child(header)
            .child(
                div()
                    .id("keybindings-rows")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows.into_iter().enumerate().map(|(ix, (label, keys, id))| {
                        let run = id.clone();
                        div()
                            .id(("keybinding-row", ix))
                            .h(px(24.))
                            .flex()
                            .items_center()
                            .px(px(20.))
                            .hover(|s| s.bg(theme::list_hover()))
                            .child(
                                div()
                                    .w(relative(0.4))
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .child(label),
                            )
                            .child(
                                div()
                                    .w(relative(0.25))
                                    .flex()
                                    .gap(px(4.))
                                    .children(keys.into_iter().map(parts::kbd)),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_color(theme::description_foreground())
                                    .child(id),
                            )
                            .on_click(move |event, window, cx| {
                                // Double-click runs the command, as in the web build.
                                if event.click_count() >= 2 {
                                    commands::execute(run.clone(), window, cx);
                                }
                            })
                    })),
            )
    }
}

// ── Activation ───────────────────────────────────────────────────────────────

pub fn activate(cx: &mut App) {
    register_core_settings(cx);
    configuration::load(cx);
    for key in ["editor.fontSize", "editor.fontFamily"] {
        apply(key, cx);
    }
    configuration::on_change(cx, apply);

    contributions::register_editor_type(cx, SETTINGS_EDITOR, |_, window, cx| {
        EditorInstance::new(cx.new(|cx| SettingsEditor::new(window, cx)))
    });
    contributions::register_editor_type(cx, KEYBINDINGS_EDITOR, |_, window, cx| {
        EditorInstance::new(cx.new(|cx| {
            let search = cx
                .new(|cx| InputState::new(window, cx).placeholder("Type to search in keybindings"));
            let sub = cx.subscribe(&search, |_, _, _: &InputEvent, cx| cx.notify());
            KeybindingsEditor {
                search,
                _subscription: sub,
            }
        }))
    });

    let open_settings = |window: &mut Window, cx: &mut App| {
        let input = EditorInput {
            type_id: SETTINGS_EDITOR,
            resource: "settings".into(),
            title: "Settings".into(),
            icon: icons::SETTINGS_GEAR,
            description: None,
        };
        editors::open_editor(input, true, window, cx);
    };
    commands::register(
        cx,
        Command::new(
            "workbench.action.openSettings",
            "Open Settings (UI)",
            open_settings,
        )
        .category("Preferences"),
    );
    commands::register(
        cx,
        Command::new(
            "workbench.action.openSettingsJson",
            "Open User Settings (JSON)",
            |window, cx| {
                let path = configuration::settings_path();
                if !path.exists() {
                    if let Some(dir) = path.parent() {
                        let _ = std::fs::create_dir_all(dir);
                    }
                    let _ = std::fs::write(&path, "{\n}\n");
                }
                super::files::open_file(Path::new(&path), true, window, cx);
            },
        )
        .category("Preferences"),
    );
    commands::register(
        cx,
        Command::new(
            "workbench.action.openGlobalKeybindings",
            "Open Keyboard Shortcuts",
            |window, cx| {
                let input = EditorInput {
                    type_id: KEYBINDINGS_EDITOR,
                    resource: "keybindings".into(),
                    title: "Keyboard Shortcuts".into(),
                    icon: icons::SETTINGS_GEAR,
                    description: None,
                };
                editors::open_editor(input, true, window, cx);
            },
        )
        .category("Preferences"),
    );
    keybindings::register(
        cx,
        "ctrl+k ctrl+s",
        "workbench.action.openGlobalKeybindings",
    );
    keybindings::register(cx, "ctrl+,", "workbench.action.openSettings");
    menus::register(
        cx,
        MenuEntry::new("file", "7_preferences", 1., "workbench.action.openSettings")
            .title("Settings"),
    );
    menus::register(
        cx,
        MenuEntry::new(
            "file",
            "7_preferences",
            2.,
            "workbench.action.openGlobalKeybindings",
        )
        .title("Keyboard Shortcuts"),
    );
    menus::register(
        cx,
        MenuEntry::new(
            "help",
            "2_reference",
            1.,
            "workbench.action.openGlobalKeybindings",
        )
        .title("Keyboard Shortcuts"),
    );
}

/// Saving settings.json in the text editor applies it at once, as in the web build.
pub fn file_saved(path: &Path, cx: &mut App) {
    if path == configuration::settings_path() {
        configuration::reload(cx);
    }
}
