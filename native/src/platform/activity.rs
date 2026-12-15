//! Whether an AI is at work in Studio: the chat while it answers, or an agent driving Studio through its tools.
//! Features report it here and others show it (the Emulator card turns amber) without knowing each other.

use std::{
    rc::Rc,
    time::{Duration, Instant},
};

use gpui_kit::{App, Global};

/// How long one tool call from an agent counts as activity.
const TOOL_CALL_HOLD: Duration = Duration::from_secs(3);

/// A test that is true while its AI is working.
type Source = Rc<dyn Fn(&App) -> bool>;

#[derive(Default)]
struct Activity {
    sources: Vec<Source>,
    last_action: Option<Instant>,
}

impl Global for Activity {}

/// A test that is true while some AI is working (the chat waiting on its answer).
pub fn register_ai_source(cx: &mut App, busy: impl Fn(&App) -> bool + 'static) {
    cx.default_global::<Activity>().sources.push(Rc::new(busy));
}

/// An agent just acted (a Studio tool call): counts as activity for a few seconds.
pub fn note_ai_action(cx: &mut App) {
    cx.default_global::<Activity>().last_action = Some(Instant::now());
    cx.refresh_windows();
    // Redraw once the hold is over, so what shows the activity goes back.
    let wait = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        wait.timer(TOOL_CALL_HOLD + Duration::from_millis(100))
            .await;
        cx.update(|cx| cx.refresh_windows());
    })
    .detach();
}

pub fn ai_active(cx: &App) -> bool {
    let Some(a) = cx.try_global::<Activity>() else {
        return false;
    };
    a.last_action.is_some_and(|t| t.elapsed() < TOOL_CALL_HOLD) || a.sources.iter().any(|s| s(cx))
}
