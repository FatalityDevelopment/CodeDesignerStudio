//! The Map Editor, in tabs of Studio's window. The editor is MapEditor, a program and repository of its own; Studio has
//! its library built in. What it registers (its pages, commands and tools) is taken over here into Studio's registries,
//! and what it asks of its window is answered with Studio's. It is on while the Map Editor pack is enabled.

use std::{path::PathBuf, rc::Rc};

use gpui_kit::App;
use map_editor_app::{
    base::{app_folder, storage},
    contrib::map_editor,
    platform as theirs,
    workbench::quick_input as their_quick_input,
};

use super::{packs, releases::Source};
use crate::{
    platform::{
        ai_tools::{self, AiServer, AiTool, Answer, Risk},
        commands::{self, Command, RunCommand},
        configuration,
        contributions::{self, EditorInput, EditorInstance},
        dialogs,
        menus::{self, MenuEntry},
        notifications::{self, Severity},
        output,
    },
    workbench::{editors, quick_input},
};

const FEATURE: &str = "map-editor";

fn is_on(cx: &App) -> bool {
    packs::is_feature_on(cx, FEATURE)
}

fn input(i: theirs::contributions::EditorInput) -> EditorInput {
    EditorInput {
        type_id: i.type_id,
        resource: i.resource,
        title: i.title,
        icon: i.icon,
        description: i.description,
    }
}

/// What the editor asks of its window.
fn host() -> theirs::host::Host {
    let data = std::env::var_os("APPDATA").map(PathBuf::from);
    theirs::host::Host {
        open_editor: |i, pinned, window, cx| editors::open_editor(input(i), pinned, window, cx),
        run_command: commands::execute_with,
        pick: |title, items, window, cx| {
            let item = |i: their_quick_input::QuickPickItem| quick_input::QuickPickItem {
                label: i.label,
                keys: i.keys,
                keywords: i.keywords,
                run: RunCommand {
                    id: i.run.id,
                    arg: i.run.arg,
                    unbound: i.run.unbound,
                },
            };
            quick_input::show(title, items.into_iter().map(item).collect(), window, cx)
        },
        ask: |title, value, then, window, cx| {
            let then = move |text: String, window: &mut _, cx: &mut _| then(text, window, cx);
            quick_input::prompt_with(title, value, then, window, cx)
        },
        notify: |cx, severity, text, channel, action| {
            let severity = match severity {
                theirs::notifications::Severity::Info => Severity::Info,
                theirs::notifications::Severity::Error => Severity::Error,
            };
            notifications::push(cx, severity, text, channel, action)
        },
        log: |cx, text| output::log(cx, text),
        setting: configuration::get,
        set_setting: configuration::update,
        dialog: |cx, what| {
            Some(match dialogs::take(cx, what)? {
                dialogs::Answer::Path(p) => theirs::dialogs::Answer::Path(p),
                dialogs::Answer::Button(b) => theirs::dialogs::Answer::Button(b),
                dialogs::Answer::Cancel => theirs::dialogs::Answer::Cancel,
            })
        },
        play: |console, disc, window, cx| {
            let game = serde_json::json!({ "console": console, "file": disc }).to_string();
            commands::execute_with("console.startGame", Some(game.into()), window, cx);
        },
        autosave: data
            .unwrap_or_default()
            .join("CodeDesignerStudio")
            .join("map-autosave"),
    }
}

/// What Claude is told with each message: the open maps.
fn context(cx: &App) -> Option<String> {
    let maps: Vec<String> = map_editor::open_maps(cx)
        .iter()
        .map(|(path, id, unsaved)| {
            let unsaved = if *unsaved { ", unsaved edits" } else { "" };
            format!("{} ({id}{unsaved})", path.display())
        })
        .collect();
    (is_on(cx) && !maps.is_empty()).then(|| format!("Open in the Map Editor: {}.", maps.join(", ")))
}

pub fn activate(cx: &mut App) {
    packs::register_feature(cx, FEATURE);
    packs::register_program(
        cx,
        FEATURE,
        packs::Emulator {
            id: FEATURE.into(),
            name: "Map Editor".into(),
            description: "The editor as a program of its own, for its MCP server and to run without Studio. The one in Studio's tabs is built in, and gets newer with Studio.".into(),
            programs: vec!["MapEditor.exe".into()],
            path_setting: None,
            args: Vec::new(),
            release: Some(Source {
                repo: "FatalityDevelopment/MapEditor".into(),
                asset: None,
            }),
            beside: None,
        },
    );
    // Prefabs, presets, the layout and the recent files are the same here and in MapEditor's own window.
    if !cfg!(test) {
        app_folder::bring_from_studio();
    }
    map_editor::activate_in(host(), cx);
    cx.on_app_quit(|_| {
        storage::flush();
        async {}
    })
    .detach();

    let made = cx.default_global::<theirs::contributions::Contributions>();
    let types: Vec<_> = made
        .editor_types
        .iter()
        .map(|t| (t.type_id, t.create.clone()))
        .collect();
    let named = made.named_editors.clone();
    for (type_id, create) in types {
        contributions::register_editor_type(cx, type_id, move |i, window, cx| {
            let i = theirs::contributions::EditorInput {
                type_id: i.type_id,
                resource: i.resource.clone(),
                title: i.title.clone(),
                icon: i.icon,
                description: i.description.clone(),
            };
            let page = create(&i, window, cx);
            EditorInstance {
                view: page.view,
                is_dirty: page.is_dirty,
                save: page.save,
                focus: page.focus,
            }
        });
    }
    for (id, make) in named {
        contributions::register_named_editor(cx, id, move |path| input(make(path)));
    }
    for command in theirs::commands::all(cx) {
        commands::register(
            cx,
            Command {
                id: command.id.clone(),
                title: command.title.clone(),
                category: command.category.clone(),
                run: command.run.clone(),
                enabled: Some(Rc::new({
                    let command = command.clone();
                    move |cx: &App| is_on(cx) && command.is_enabled(cx)
                })),
                hidden: command.hidden,
            },
        );
    }
    for (order, command) in [(5., "mapEditor.openMap"), (6., "mapEditor.openAssets")] {
        menus::register(cx, MenuEntry::new("file", "2_open", order, command));
    }

    ai_tools::register_server(
        cx,
        AiServer {
            id: FEATURE,
            description: "The Map Editor: the AI opens SOCOM II maps, reads what they place, moves, copies, places and deletes it, \
                          looks at the result and saves it. It is on while the Map Editor pack is enabled.",
            instructions: map_editor::AI_INSTRUCTIONS,
            enabled: is_on,
        },
    );
    ai_tools::register_context(cx, context);
    for tool in map_editor::ai_tools() {
        let run = tool.run;
        let risk = match tool.risk {
            theirs::ai_tools::Risk::Read => Risk::Read,
            theirs::ai_tools::Risk::Write => Risk::Write,
        };
        let mut mine = AiTool::pictured(
            tool.name,
            risk,
            tool.description,
            tool.input,
            move |args, cx, done| {
                let answer = |a: theirs::ai_tools::Answer| Answer {
                    text: a.text,
                    png: a.png,
                };
                run(args, cx, Box::new(move |r, cx| done(r.map(answer), cx)))
            },
        )
        .on(FEATURE);
        mine.exclusive = tool.exclusive;
        ai_tools::register(cx, mine);
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use gpui_kit::TestAppContext;
    use serde_json::json;

    use super::*;

    #[gpui_kit::test]
    fn the_editor_goes_with_the_pack(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::component::init(cx);
            packs::activate(cx);
            activate(cx);
            let on = |cx: &App| ai_tools::servers(cx).iter().any(|s| s.id == FEATURE);
            let open = |cx: &App| {
                commands::get(cx, "mapEditor.openMap")
                    .unwrap()
                    .is_enabled(cx)
            };
            assert!(on(cx) && open(cx) && ai_tools::find(cx, "assets_open").is_some());
            // Its files open in a tab here.
            let map = contributions::file_editor(cx, Path::new("C:\\Maps\\M51.ZDB")).unwrap();
            assert_eq!(
                (map.type_id, map.title.as_ref()),
                ("mapEditor.map", "M51.ZDB")
            );
            assert!(contributions::editor_type(cx, map.type_id).is_some());
            // It reads Studio's settings.
            configuration::set_unsaved(cx, "mapEditor.moveSpeed", json!(70));
            let speed = |cx: &App| theirs::configuration::get_f64(cx, "mapEditor.moveSpeed");
            assert_eq!(speed(cx), 70.);
            configuration::set_unsaved(cx, "console.disabledPacks", json!(["map-editor"]));
            assert!(!on(cx) && !open(cx) && ai_tools::find(cx, "assets_open").is_none());
        });
    }

    #[gpui_kit::test]
    fn its_tools_answer_and_its_notices_show_here(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::component::init(cx);
            activate(cx);
            theirs::notifications::info(cx, "Saved.");
            assert_eq!(notifications::all(cx)[0].text.as_ref(), "Saved.");
            let tool = ai_tools::find(cx, "assets_sessions").unwrap();
            let told: Rc<std::cell::RefCell<Option<String>>> = Rc::default();
            let out = told.clone();
            let done = Box::new(move |r: Result<Answer, String>, _: &mut App| {
                *out.borrow_mut() = Some(r.unwrap().text)
            });
            (tool.run)(json!({}), cx, done);
            assert_eq!(told.take().as_deref(), Some("[]"));
            assert_eq!(context(cx), None);
            // An answer given ahead reaches its dialogs.
            dialogs::preset(cx, dialogs::Answer::Cancel);
            assert!((host().dialog)(cx, "file dialog: Open Map".into()).is_some());
            assert!(dialogs::last(cx).unwrap().contains("Open Map"));
        });
    }
}
