//! Windows' own dialogs (file pickers, save-as, questions such as "Save changes?"), as features open them. They are
//! the one part of the program the chat's studio tools cannot click, so an answer can be given ahead
//! (ui_dialog_answer): the next dialog the program opens, within a minute, takes it instead of showing.

use std::{
    future::Future,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use futures::future::{Either, ready};
use gpui_kit::{App, Global, PathPromptOptions, PromptLevel, Window};

/// How a dialog is answered ahead.
#[derive(Clone, Debug, PartialEq)]
pub enum Answer {
    /// A file or folder (file pickers and save-as).
    Path(PathBuf),
    /// A question's button, by its label.
    Button(String),
    /// Cancel it.
    Cancel,
}

const VALID_FOR: Duration = Duration::from_secs(60);

#[derive(Default)]
struct Dialogs {
    preset: Option<(Answer, Instant)>,
    /// The last dialog opened, and whether it was answered ahead.
    last: Option<String>,
}

impl Global for Dialogs {}

/// Answers the next dialog (within a minute).
pub fn preset(cx: &mut App, answer: Answer) {
    cx.default_global::<Dialogs>().preset = Some((answer, Instant::now()));
}

/// The answer waiting for a dialog, if any (for ui_state).
pub fn pending(cx: &App) -> Option<Answer> {
    cx.try_global::<Dialogs>()
        .and_then(|d| d.preset.clone())
        .filter(|(_, at)| at.elapsed() < VALID_FOR)
        .map(|(a, _)| a)
}

/// The last dialog the program opened (for ui_state).
pub fn last(cx: &App) -> Option<String> {
    cx.try_global::<Dialogs>().and_then(|d| d.last.clone())
}

fn take(cx: &mut App, what: String) -> Option<Answer> {
    let d = cx.default_global::<Dialogs>();
    let answer = d
        .preset
        .take()
        .filter(|(_, at)| at.elapsed() < VALID_FOR)
        .map(|(a, _)| a);
    d.last = Some(match &answer {
        Some(a) => format!("{what} (answered ahead: {a:?})"),
        None => what,
    });
    answer
}

type Paths = Result<Result<Option<Vec<PathBuf>>, ()>, ()>;
type NewPath = Result<Result<Option<PathBuf>, ()>, ()>;

/// A file or folder picker: as `App::prompt_for_paths`.
pub fn prompt_for_paths(
    cx: &mut App,
    options: PathPromptOptions,
) -> impl Future<Output = Paths> + use<> {
    let what = format!(
        "file dialog: {}",
        options.prompt.as_deref().unwrap_or("Open")
    );
    match take(cx, what) {
        Some(Answer::Path(p)) => Either::Left(ready(Ok(Ok(Some(vec![p]))))),
        Some(_) => Either::Left(ready(Ok(Ok(None)))),
        None => {
            let answer = cx.prompt_for_paths(options);
            Either::Right(async move {
                match answer.await {
                    Ok(Ok(paths)) => Ok(Ok(paths)),
                    Ok(Err(_)) => Ok(Err(())),
                    Err(_) => Err(()),
                }
            })
        }
    }
}

/// A save-as dialog: as `App::prompt_for_new_path`.
pub fn prompt_for_new_path(
    cx: &mut App,
    dir: &Path,
    suggested: Option<&str>,
) -> impl Future<Output = NewPath> + use<> {
    let what = format!("save dialog: {}", suggested.unwrap_or("(new file)"));
    match take(cx, what) {
        Some(Answer::Path(p)) => Either::Left(ready(Ok(Ok(Some(p))))),
        Some(_) => Either::Left(ready(Ok(Ok(None)))),
        None => {
            let answer = cx.prompt_for_new_path(dir, suggested);
            Either::Right(async move {
                match answer.await {
                    Ok(Ok(path)) => Ok(Ok(path)),
                    Ok(Err(_)) => Ok(Err(())),
                    Err(_) => Err(()),
                }
            })
        }
    }
}

/// A question with buttons: as `Window::prompt`; the answer is the button's index.
pub fn prompt(
    window: &mut Window,
    cx: &mut App,
    level: PromptLevel,
    message: &str,
    detail: Option<&str>,
    buttons: &[&str],
) -> impl Future<Output = Result<usize, ()>> + use<> {
    let what = format!("question: {message} [{}]", buttons.join(" / "));
    match take(cx, what) {
        Some(Answer::Button(label)) => {
            let ix = buttons
                .iter()
                .position(|b| b.eq_ignore_ascii_case(label.trim()));
            Either::Left(ready(ix.ok_or(())))
        }
        Some(_) => Either::Left(ready(Err(()))),
        None => {
            let answer = window.prompt(level, message, detail, buttons, cx);
            Either::Right(async move { answer.await.map_err(|_| ()) })
        }
    }
}
