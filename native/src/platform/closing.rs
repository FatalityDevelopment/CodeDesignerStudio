//! What features do before the window closes (the running emulator saves its memory cards). The program's quit
//! handlers come too late for that: GPUI gives them a fraction of a second.

use std::{rc::Rc, time::Duration};

use futures::future::{LocalBoxFuture, join_all, select};
use gpui_kit::{App, Global};

/// Starts the work, or answers None when there is none to do.
type Before = Rc<dyn Fn(&mut App) -> Option<LocalBoxFuture<'static, ()>>>;

#[derive(Default)]
struct Closing(Vec<Before>);

impl Global for Closing {}

/// The window closes after this long even when the work has not ended.
const AT_MOST: Duration = Duration::from_secs(8);

pub fn before_close(
    cx: &mut App,
    work: impl Fn(&mut App) -> Option<LocalBoxFuture<'static, ()>> + 'static,
) {
    cx.default_global::<Closing>().0.push(Rc::new(work));
}

/// Starts all the work; None when there is none.
pub fn start(cx: &mut App) -> Option<LocalBoxFuture<'static, ()>> {
    let work = cx.default_global::<Closing>().0.clone();
    let running: Vec<_> = work.iter().filter_map(|w| w(cx)).collect();
    if running.is_empty() {
        return None;
    }
    let timer = cx.background_executor().timer(AT_MOST);
    Some(Box::pin(async move {
        select(join_all(running), Box::pin(timer)).await;
    }))
}
