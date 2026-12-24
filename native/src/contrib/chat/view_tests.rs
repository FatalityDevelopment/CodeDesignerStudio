//! The chat's view as it is used: typing in a long chat, copying what it shows, its pictures.

use std::{collections::HashMap, time::Instant};

use gpui_kit::{
    AppContext, Entity, Modifiers, MouseButton, Pixels, Point, TestAppContext, VisualTestContext,
    base::TextSelection, point, px,
};
use serde_json::json;

use super::{
    Chat, ChatView,
    session::ChatSession,
    transcript::{ChatItem, ToolStatus, Transcript},
};

/// A chat with these items, in a window as Studio's.
fn opened(
    items: Vec<ChatItem>,
    images: HashMap<String, Vec<String>>,
    cx: &mut TestAppContext,
) -> (Entity<ChatView>, &mut VisualTestContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        super::register_settings(cx);
        let session = cx.new(|_| {
            let mut s = ChatSession::load("view-tests-none");
            // Nothing of a test is kept.
            s.mark_deleted();
            s.transcript = Transcript::new(items);
            s.transcript.images = images;
            s
        });
        cx.set_global(Chat {
            session,
            view: None,
            tabs: Vec::new(),
            background: Vec::new(),
        });
    });
    let mut view = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let chat = cx.new(|cx| ChatView::new(false, window, cx));
        view = Some(chat.clone());
        gpui_kit::base::Root::new(chat, window, cx)
    });
    cx.run_until_parked();
    (view.unwrap(), cx)
}

fn user(id: &str, text: &str) -> ChatItem {
    ChatItem::User {
        id: id.into(),
        text: text.into(),
        queued: false,
    }
}

fn reply(id: &str, text: &str) -> ChatItem {
    ChatItem::Text {
        id: id.into(),
        text: text.into(),
        parent: None,
    }
}

fn tool(id: &str, name: &str, input: serde_json::Value, result: &str) -> ChatItem {
    ChatItem::Tool {
        id: id.into(),
        name: name.into(),
        input,
        status: ToolStatus::Done,
        result: Some(result.into()),
        parent: None,
        result_tokens: None,
    }
}

/// What typing a character takes, in microseconds, in a chat of `turns` turns.
fn keystroke(turns: usize, cx: &mut TestAppContext) -> u128 {
    let mut items = Vec::new();
    for i in 0..turns {
        items.push(user(&format!("u{i}"), "What does `sub_00123450` do?"));
        items.push(tool(
            &format!("t{i}"),
            "Bash",
            json!({ "command": "ls" }),
            &"00100000  lw v0, 0(a0)\n".repeat(200),
        ));
        items.push(reply(
            &format!("r{i}"),
            "It **loads** a word.\n\n- one\n- two\n\n```c\nint x = 1;\n```\n",
        ));
    }
    let (view, cx) = opened(items, HashMap::new(), cx);
    cx.update(|window, cx| {
        let input = view.read(cx).input.clone();
        input.update(cx, |s, cx| s.focus(window, cx));
    });
    cx.simulate_input("a");
    let start = Instant::now();
    for _ in 0..10 {
        cx.simulate_input("x");
    }
    start.elapsed().as_micros() / 10
}

#[gpui_kit::test]
fn typing_costs_the_same_in_a_long_chat(cx: &mut TestAppContext) {
    let short = keystroke(10, cx);
    let long = keystroke(400, &mut cx.new_app());
    eprintln!("a keystroke: {short} us with 10 turns, {long} us with 400");
    assert!(long < short.max(1000) * 5, "{short} us, then {long} us");
}

/// The first and the last place in the window where text can be selected, in reading order.
fn text_ends(cx: &mut VisualTestContext) -> [Point<Pixels>; 2] {
    let size = cx.update(|window, _| window.viewport_size());
    let mut selectable = |at: &Point<Pixels>| {
        // A text is only found under the mouse.
        cx.simulate_mouse_move(*at, None, Modifiers::default());
        cx.update(|window, cx| TextSelection::is_selectable_at(*at, window, cx))
    };
    let places: Vec<Point<Pixels>> = (0..f32::from(size.height) as usize)
        .step_by(6)
        .flat_map(|y| {
            (0..f32::from(size.width) as usize)
                .step_by(24)
                .map(move |x| point(px(x as f32), px(y as f32)))
        })
        .collect();
    let first = places.iter().find(|at| selectable(at));
    let last = places.iter().rev().find(|at| selectable(at));
    [*first.expect("text"), *last.expect("text")]
}

fn drag(from: Point<Pixels>, to: Point<Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_mouse_down(from, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(to, Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
}

/// Drags over all of the chat's text and copies.
fn copied(cx: &mut VisualTestContext) -> String {
    let [first, last] = text_ends(cx);
    drag(first, last, cx);
    cx.simulate_keystrokes("ctrl-c");
    cx.read_from_clipboard()
        .and_then(|c| c.text())
        .unwrap_or_default()
}

#[gpui_kit::test]
fn copies_what_it_shows_in_its_order(cx: &mut TestAppContext) {
    let (view, cx) = opened(
        vec![
            user("u", "my question"),
            reply("r", "the **first** reply"),
            tool("t", "Bash", json!({ "command": "ls" }), "00123450 result"),
            reply("s", "the last reply"),
        ],
        HashMap::new(),
        cx,
    );
    view.update(cx, |v, cx| {
        v.open.insert("t".into());
        cx.notify();
    });
    // As in use: the message box has the keyboard.
    cx.update(|window, cx| {
        let input = view.read(cx).input.clone();
        input.update(cx, |s, cx| s.focus(window, cx));
    });
    cx.run_until_parked();
    let text = copied(cx);
    let mut at = 0;
    for part in [
        "question",
        "the first reply",
        "ls",
        "00123450 result",
        "the last reply",
    ] {
        let found = text[at..].find(part);
        assert!(found.is_some(), "{part:?} is not next in {text:?}");
        at += found.unwrap();
    }
}

/// A picture Claude read shows as it was when it was read: once, and not as its file is now.
#[gpui_kit::test]
fn a_picture_read_is_shown_once(cx: &mut TestAppContext) {
    let returned = "kept/by-its-content.png".to_owned();
    let read = json!({ "file_path": "C:\\shots\\screen.png" });
    let (_, cx) = opened(
        vec![user("u", "look"), tool("t", "Read", read, "")],
        HashMap::from([("t".to_owned(), vec![returned])]),
        cx,
    );
    assert!(cx.debug_bounds("pic-t-0").is_some());
    assert!(cx.debug_bounds("pic-t-1").is_none());
}

#[gpui_kit::test]
fn the_input_and_the_pickers_are_the_engines(cx: &mut TestAppContext) {
    use super::engine::{Engine, SETTING};
    let (view, cx) = opened(Vec::new(), HashMap::new(), cx);
    for engine in [Engine::ChatGpt, Engine::Gemini, Engine::Claude] {
        // Its program is not asked for its models.
        cx.update(|window, cx| {
            let set = crate::platform::configuration::set_unsaved;
            set(cx, SETTING, json!(engine.id()));
            set(cx, engine.path_key(), json!("/nowhere/at/all"));
            window.refresh();
        });
        cx.run_until_parked();
        cx.update(|_, cx| {
            let options = super::options(cx);
            assert_eq!(options.engine, engine);
            assert_eq!(Engine::of_account(&options.account), engine);
            assert_eq!(view.read(cx).asks, engine);
            assert_eq!(view.read(cx).session.read(cx).engine(cx), engine);
        });
    }
}

/// Up and Down choose among what the input suggests, Enter puts it in, and Esc puts the list away.
#[gpui_kit::test]
fn the_arrow_keys_choose_a_suggestion(cx: &mut TestAppContext) {
    let (view, cx) = opened(vec![user("u", "hi")], HashMap::new(), cx);
    cx.update(|window, cx| {
        let v = view.read(cx);
        let (session, input) = (v.session.clone(), v.input.clone());
        session.update(cx, |s, _| {
            s.capabilities = Some(json!({ "commands": [{ "name": "one" }, { "name": "two" }] }));
        });
        input.update(cx, |s, cx| s.focus(window, cx));
    });
    let typed = |cx: &mut VisualTestContext| {
        cx.update(|_, cx| view.read(cx).input.read(cx).value().to_string())
    };
    cx.simulate_input("/");
    cx.simulate_keystrokes("down enter");
    cx.simulate_input("more");
    assert_eq!(typed(cx), "/two more");
    cx.simulate_keystrokes("ctrl-a backspace");
    cx.simulate_input("/");
    // Up from the first is the last.
    cx.simulate_keystrokes("up enter");
    assert_eq!(typed(cx), "/compact ");
    cx.simulate_keystrokes("ctrl-a backspace");
    cx.simulate_input("/");
    cx.simulate_keystrokes("escape");
    let left = view.update(cx, |v, cx| v.suggestions(cx).len());
    assert_eq!(left, 0);
    // Typed anew, it suggests again.
    cx.simulate_keystrokes("backspace");
    cx.simulate_input("/");
    assert_eq!(view.update(cx, |v, cx| v.suggestions(cx).len()), 3);
}

/// Scrolled up, a button leads back to the end.
#[gpui_kit::test]
fn a_button_leads_back_to_the_end(cx: &mut TestAppContext) {
    let items = (0..60)
        .map(|i| reply(&format!("r{i}"), "One line.\n\nAnd another."))
        .collect();
    let (view, cx) = opened(items, HashMap::new(), cx);
    assert!(cx.debug_bounds("chat-to-end").is_none());
    view.update(cx, |v, cx| {
        v.list.scroll_by(px(-900.));
        cx.notify();
    });
    cx.run_until_parked();
    let button = cx.debug_bounds("chat-to-end").expect("shown");
    cx.simulate_click(button.center(), Modifiers::default());
    cx.run_until_parked();
    assert!(view.read_with(cx, |v, _| v.list.is_following_tail()));
    assert!(cx.debug_bounds("chat-to-end").is_none());
}
