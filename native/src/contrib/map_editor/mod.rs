//! The Map Editor: SOCOM II's maps in 3D, with everything they place in a list, moved, copied, placed and deleted
//! with the mouse or by numbers, undone, and saved over the map, to a copy or as a memory card pack. The formats, the
//! edits and the drawing are the `map-editor` crate's; this is their page, and the MCP server that gives Claude the
//! same (tools.rs).
//!
//! It is the feature of the Map Editor extension pack (`packs/map-editor/extension.json`): while that is disabled,
//! its commands, its editor and its server are not there.

mod fields;
mod maps;
mod minimap;
mod page;
mod side;
mod things;
mod tools;
mod viewport;

use std::path::Path;

use gpui_kit::{App, AppContext, Focusable, Window};

use crate::{
    base::icons,
    contrib::packs,
    platform::{
        commands::{self, Command},
        contributions::{self, EditorInput, EditorInstance},
        dialogs::{self, FileType},
        menus::{self, MenuEntry},
    },
    workbench::editors,
};

const FEATURE: &str = "map-editor";
const EDITOR: &str = "mapEditor.map";
const OPEN: &str = "mapEditor.openMap";
const OPEN_FOLDER: &str = "mapEditor.openMapFolder";

fn is_on(cx: &App) -> bool {
    packs::is_feature_on(cx, FEATURE)
}

fn input(path: &Path) -> EditorInput {
    EditorInput {
        type_id: EDITOR,
        resource: path.display().to_string().into(),
        title: path
            .file_name()
            .unwrap_or(path.as_os_str())
            .to_string_lossy()
            .into_owned()
            .into(),
        icon: icons::GLOBE,
        // Its folder, which tells tabs of the same name apart.
        description: path.parent().map(|p| p.display().to_string().into()),
    }
}

/// Shows a map in its tab.
fn show(path: &Path, window: &mut Window, cx: &mut App) {
    editors::open_editor(input(path), true, window, cx);
}

fn package_types() -> [FileType; 1] {
    [FileType {
        name: "SOCOM II map".into(),
        extensions: vec!["zdb".into(), "cdb".into()],
    }]
}

pub fn activate(cx: &mut App) {
    packs::register_feature(cx, FEATURE);
    contributions::register_editor_type(cx, EDITOR, |input, window, cx| {
        let path = input.resource.to_string();
        let view = cx.new(|cx| page::MapPage::new(path.into(), window, cx));
        let mut instance = EditorInstance::new(view.clone());
        let (dirty, save) = (view.clone(), view.clone());
        instance.is_dirty = Some(std::rc::Rc::new(move |cx| dirty.read(cx).is_dirty(cx)));
        instance.save = Some(std::rc::Rc::new(move |_, cx| {
            save.update(cx, |p, cx| p.save(cx));
        }));
        instance.focus = Some(std::rc::Rc::new(move |window, cx| {
            view.read(cx).focus_handle(cx).focus(window, cx)
        }));
        instance
    });
    contributions::register_named_editor(cx, EDITOR, input);
    commands::register(
        cx,
        Command::with_arg(OPEN, "Open Map…", |path, window, cx| {
            if let Some(path) = path {
                return show(Path::new(path.as_ref()), window, cx);
            }
            let picked = dialogs::open_file(window, cx, "Open Map", &package_types());
            window
                .spawn(cx, async move |cx| {
                    if let Some(path) = picked.await {
                        let _ = cx.update(|window, cx| show(&path, window, cx));
                    }
                })
                .detach();
        })
        .category("Map Editor")
        .enabled(is_on),
    );
    commands::register(
        cx,
        Command::new(OPEN_FOLDER, "Open Map Folder…", |window, cx| {
            let picked = dialogs::prompt_for_paths(
                cx,
                gpui_kit::PathPromptOptions {
                    files: false,
                    directories: true,
                    multiple: false,
                    prompt: Some("Open Map Folder".into()),
                },
            );
            window
                .spawn(cx, async move |cx| {
                    if let Ok(Ok(Some(paths))) = picked.await
                        && let Some(path) = paths.first()
                    {
                        let _ = cx.update(|window, cx| show(path, window, cx));
                    }
                })
                .detach();
        })
        .category("Map Editor")
        .enabled(is_on),
    );
    menus::register(cx, MenuEntry::new("file", "2_open", 5., OPEN));
    tools::activate(cx);
}

#[cfg(test)]
mod tests {
    use gpui_kit::{Modifiers, MouseButton, TestAppContext, VisualTestContext, point, px, size};
    use map_editor::{fixture::Folder, matrix::position_of, zipper::geo::At};
    use serde_json::{Value, json};

    use super::*;
    use crate::platform::{
        ai_tools::{self, Answer},
        configuration,
    };

    fn start(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::component::init(cx);
            activate(cx);
        });
    }

    fn call(cx: &mut TestAppContext, name: &str, args: Value) -> Result<Answer, String> {
        let answer = std::rc::Rc::new(std::cell::RefCell::new(None));
        let out = answer.clone();
        cx.update(|cx| {
            let tool = ai_tools::find(cx, name).expect(name);
            let done = Box::new(move |a: Result<Answer, String>, _: &mut App| {
                *out.borrow_mut() = Some(a);
            });
            (tool.run)(args, cx, done);
        });
        cx.run_until_parked();
        answer.take().expect("an answer")
    }

    fn json(answer: Result<Answer, String>) -> Value {
        serde_json::from_str(&answer.unwrap().text).unwrap()
    }

    #[gpui_kit::test]
    fn claude_reads_and_edits_an_open_map(cx: &mut TestAppContext) {
        start(cx);
        let folder = Folder::new("studio-tools");
        let path = folder.zdb();
        // Without a window: what a tool does, without the tab.
        cx.update(|cx| maps::open(path.clone(), cx, |m, _| assert!(m.is_ok())));
        cx.run_until_parked();
        let sessions = json(call(cx, "assets_sessions", json!({})));
        assert_eq!(sessions.as_array().unwrap().len(), 1);
        let scene = json(call(cx, "assets_map_scene", json!({ "kind": "clutter" })));
        let before = scene["instances"][0]["position"].clone();
        let to = json!([5.0, 0.0, -2.0]);
        let op = json!({ "op": "moveClutter", "clutterIndex": 0, "position": to });
        call(cx, "assets_edit", json!({ "op": op })).unwrap();
        let place = |cx: &mut TestAppContext| {
            json(call(cx, "assets_map_scene", json!({ "kind": "clutter" })))["instances"][0]["position"].clone()
        };
        assert_eq!(place(cx), to);
        let view = json!({ "clutterIndex": 0, "width": 200, "height": 100 });
        let picture = call(cx, "assets_view", view).unwrap();
        assert!(picture.png.is_some_and(|p| p.starts_with("iVBOR")));
        assert!(call(cx, "assets_close", json!({ "session": "map1" })).is_err());
        call(cx, "assets_undo", json!({})).unwrap();
        assert_eq!(place(cx), before);
        call(cx, "assets_close", json!({ "session": "map1" })).unwrap();
        assert!(call(cx, "assets_status", json!({})).is_err());
    }

    #[gpui_kit::test]
    fn the_server_goes_with_the_pack(cx: &mut TestAppContext) {
        start(cx);
        cx.update(|cx| {
            let on = |cx: &App| ai_tools::servers(cx).iter().any(|s| s.id == FEATURE);
            assert!(on(cx) && ai_tools::find(cx, "assets_open").is_some());
            assert!(commands::get(cx, OPEN).unwrap().is_enabled(cx));
            packs::activate(cx);
            configuration::set_unsaved(cx, "console.disabledPacks", json!(["map-editor"]));
            assert!(!on(cx) && ai_tools::find(cx, "assets_open").is_none());
            assert!(!commands::get(cx, OPEN).unwrap().is_enabled(cx));
        });
    }

    #[gpui_kit::test]
    fn the_page_moves_what_is_dragged(cx: &mut TestAppContext) {
        start(cx);
        let folder = Folder::new("studio-page");
        let path = folder.zdb();
        let (page, cx) = cx.add_window_view(|window, cx| page::MapPage::new(path, window, cx));
        cx.simulate_resize(size(px(1000.), px(700.)));
        cx.run_until_parked();
        let map = cx.update(|_, cx| maps::list(cx)[0].clone());
        let view = page.read_with(cx, |p, _| p.view().expect("the map is open"));
        let rest = |cx: &mut VisualTestContext| {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(500));
            cx.run_until_parked();
        };
        rest(cx);
        // The first crate, from near.
        let place = |cx: &mut VisualTestContext| {
            map.read_with(cx, |m, _| {
                let all = m.session.package.instances().unwrap();
                let i = all
                    .iter()
                    .position(|i| i.kind == map_editor::zipper::geo::Kind::Reference)
                    .unwrap();
                (all[i].at, all[i].model.clone(), position_of(&all[i].matrix))
            })
        };
        let (at, model, before) = place(cx);
        assert!(matches!(at, At::Geo(_)));
        view.update(cx, |v, cx| {
            v.select(vec![things::Pick::Placed { at, model }], cx);
            v.frame_selected(cx);
        });
        rest(cx);
        // Its arrow along X.
        let (from, to) = view.read_with(cx, |v, _| {
            let on = |far: f32| v.on_screen([before[0] + far, before[1], before[2]]);
            let long = v.arrow(before);
            (on(long * 0.7), on(long * 0.7 + 3.))
        });
        let [from, to] = [from, to].map(|[x, y]| point(px(x), px(y)));
        cx.simulate_mouse_move(from, None, Modifiers::default());
        cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
        cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
        rest(cx);
        let (_, _, after) = place(cx);
        assert!(
            (after[0] - before[0] - 3.).abs() < 0.3,
            "{before:?} {after:?}"
        );
        assert!((after[1], after[2]) == (before[1], before[2]));
        assert!(page.read_with(cx, |p, cx| p.is_dirty(cx)));
        cx.simulate_keystrokes("ctrl-z");
        rest(cx);
        assert_eq!(place(cx).2, before);
        // A click on it from where it is seen selects it again.
        cx.simulate_keystrokes("escape");
        assert!(view.read_with(cx, |v, _| v.selected.is_empty()));
        let [x, y] = view.read_with(cx, |v, _| {
            v.on_screen([before[0], before[1] + 0.5, before[2]])
        });
        cx.simulate_click(point(px(x), px(y)), Modifiers::default());
        rest(cx);
        assert!(view.read_with(cx, |v, _| !v.selected.is_empty()));
        cx.simulate_keystrokes("ctrl-d");
        rest(cx);
        let count = |cx: &mut VisualTestContext| {
            map.read_with(cx, |m, _| m.session.package.instances().unwrap().len())
        };
        let more = count(cx);
        cx.simulate_keystrokes("delete");
        rest(cx);
        assert_eq!(count(cx), more - 1);
    }

    #[gpui_kit::test]
    fn several_things_are_worked_on_at_once(cx: &mut TestAppContext) {
        use viewport::Mode;
        start(cx);
        let folder = Folder::new("studio-many");
        let path = folder.zdb();
        let (page, cx) = cx.add_window_view(|window, cx| page::MapPage::new(path, window, cx));
        cx.simulate_resize(size(px(1000.), px(700.)));
        let rest = |cx: &mut VisualTestContext| {
            cx.executor()
                .advance_clock(std::time::Duration::from_millis(500));
            cx.run_until_parked();
        };
        rest(cx);
        let map = cx.update(|_, cx| maps::list(cx)[0].clone());
        let view = page.read_with(cx, |p, _| p.view().expect("the map is open"));
        let places = |cx: &mut VisualTestContext| {
            map.read_with(cx, |m, _| -> Vec<[f32; 3]> {
                let all = m.session.package.instances().unwrap();
                all[1..].iter().map(|i| position_of(&i.matrix)).collect()
            })
        };
        let before = places(cx);
        view.update(cx, |v, cx| {
            let [w, h] = v.size().map(|s| s as f32);
            v.select_in([0., 0.], [w, h], cx);
            // The points stay.
            v.selected
                .retain(|p| matches!(p, things::Pick::Placed { .. }));
            v.move_by([0., 7., 0.], cx);
        });
        rest(cx);
        let after = places(cx);
        assert!(before.len() > 3 && after.iter().zip(&before).all(|(a, b)| a[1] == b[1] + 7.));
        view.update(cx, |v, cx| {
            v.drop_down(cx);
            v.duplicate(cx);
        });
        rest(cx);
        assert_eq!(places(cx).len(), before.len() * 2);
        assert_eq!(view.read_with(cx, |v, _| v.selected.len()), before.len());
        view.update(cx, |v, cx| v.delete(cx));
        rest(cx);
        assert_eq!(places(cx), before);

        // A stroke of the brush is one step, and is taken away again by the same.
        view.update(cx, |v, cx| {
            v.set_mode(Mode::Brush("tree".into()), cx);
            v.start_stroke("tree", cx);
            v.paint("tree", [-50., 0., -50.], false, cx);
            v.end_stroke("tree", cx);
        });
        rest(cx);
        let painted = places(cx).len() - before.len();
        assert!(painted > 3, "{painted}");
        view.update(cx, |v, cx| {
            v.start_stroke("tree", cx);
            v.paint("tree", [-50., 0., -50.], true, cx);
            v.end_stroke("tree", cx);
        });
        rest(cx);
        assert_eq!(places(cx).len(), before.len());
        // Every panel draws.
        for side in [
            page::Beside::Place,
            page::Beside::Actions,
            page::Beside::Mission,
            page::Beside::History,
        ] {
            page.update(cx, |p, cx| {
                p.beside = side;
                p.action = Some(0);
                p.unfolded = Some("actor 0".into());
                cx.notify();
            });
            rest(cx);
        }
        map.update(cx, |m, cx| m.go_to_step(0, cx)).unwrap();
        rest(cx);
        assert!(!page.read_with(cx, |p, cx| p.is_dirty(cx)));
    }
}
