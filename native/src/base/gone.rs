//! Which of the files and folders a list names are gone (a disc image moved, a drive unplugged). They are looked at
//! off the UI thread, as a sleeping disk or a network drive takes seconds to answer: until it does, one counts as
//! there.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use gpui_kit::{App, Global};

/// How long an answer is good for: a list that stays open sees a drive come back.
const FOR: Duration = Duration::from_secs(5);

#[derive(Default)]
struct Looked(HashMap<PathBuf, (Instant, bool)>);

impl Global for Looked {}

/// Whether `path` was gone when last looked at.
pub fn is_gone(cx: &App, path: &Path) -> bool {
    cx.try_global::<Looked>()
        .and_then(|l| l.0.get(path))
        .is_some_and(|(_, gone)| *gone)
}

/// Looks at those of `paths` not looked at lately; the windows are drawn again when an answer changed. Cheap enough
/// to call each time a list is drawn.
pub fn look(cx: &mut App, paths: impl IntoIterator<Item = PathBuf>) {
    let looked = &mut cx.default_global::<Looked>().0;
    let now = Instant::now();
    let mut due = Vec::new();
    for path in paths {
        let last = looked.get(&path);
        if last.is_some_and(|(at, _)| now.duration_since(*at) < FOR) {
            continue;
        }
        let gone = last.is_some_and(|(_, gone)| *gone);
        looked.insert(path.clone(), (now, gone));
        due.push(path);
    }
    if due.is_empty() {
        return;
    }
    let found = cx.background_executor().spawn(async move {
        due.into_iter()
            .map(|p| {
                let gone = !p.exists();
                (p, gone)
            })
            .collect::<Vec<_>>()
    });
    cx.spawn(async move |cx| {
        let found = found.await;
        cx.update(|cx| {
            let looked = &mut cx.default_global::<Looked>().0;
            let mut changed = false;
            for (path, gone) in found {
                let last = looked.insert(path, (Instant::now(), gone));
                changed |= last.is_some_and(|(_, was)| was != gone);
            }
            if changed {
                cx.refresh_windows();
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[gpui_kit::test]
    fn says_which_files_are_gone(cx: &mut gpui_kit::TestAppContext) {
        let here = std::env::temp_dir();
        let gone = here.join("cds-no-such-file.iso");
        cx.update(|cx| {
            look(cx, [here.clone(), gone.clone()]);
            assert!(!is_gone(cx, &gone), "not known yet");
        });
        cx.run_until_parked();
        cx.update(|cx| {
            assert!(is_gone(cx, &gone));
            assert!(!is_gone(cx, &here));
        });
    }
}
