//! Change Game: another game in the emulator that runs (Target.LoadGame), without starting it again. What Studio
//! keeps per game (breakpoints, labels, saved addresses, cheats) follows by itself once the emulator describes the
//! new one (`target::refresh_description`).
//!
//! No capability says whether an emulator can: PS2 and Xbox emulators take their game when they start, and answer
//! that they do not implement the call. So it is asked first, with a system no emulator has, which loads nothing.

use std::{path::PathBuf, time::Duration};

use gpui_kit::{App, AsyncWindowContext, PromptLevel, SharedString, Window};

use super::{
    cdp::{self, Cdp, pb},
    target,
};
use crate::platform::{
    commands::{self, Command},
    dialogs::{self, FileType},
    menus::{self, MenuEntry},
    notifications,
};

const LOAD: &str = "console.loadGame";
const UNLOAD: &str = "console.unloadGame";
/// The system named to ask whether games can be changed.
const NO_SYSTEM: &str = "studio-asks";
/// How long the question may take: an emulator that hangs is not waited for.
const ANSWER_WAIT: Duration = Duration::from_secs(10);

pub fn register(cx: &mut App) {
    for command in [
        Command::with_arg(LOAD, "Change Game…", |path, window, cx| {
            change(
                Change::To(path.map(|p| PathBuf::from(p.to_string()))),
                window,
                cx,
            )
        })
        .category("Run")
        .enabled(target::is_connected),
        Command::new(UNLOAD, "Take the Game Out", |window, cx| {
            change(Change::Out, window, cx)
        })
        .category("Run")
        .enabled(|cx| target::is_connected(cx) && running(cx).is_some()),
    ] {
        commands::register(cx, command);
    }
    menus::register(cx, MenuEntry::new("run", "1_debug", 4., LOAD));
    menus::register(cx, MenuEntry::new("run", "1_debug", 5., UNLOAD));
}

enum Change {
    /// To this file, or to one that is asked for.
    To(Option<PathBuf>),
    Out,
}

/// The game in the emulator, as a person calls it.
fn running(cx: &App) -> Option<String> {
    let game = target::description(cx)?.game.as_ref()?;
    let file = std::path::Path::new(&game.path)
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    Some(
        [&game.title, &file, &game.serial]
            .into_iter()
            .map(|t| t.trim())
            .find(|t| !t.is_empty())
            .unwrap_or("The game")
            .to_owned(),
    )
}

/// Whether the emulator can change games, and if so the kinds of files it opens.
async fn ask(cdp: Cdp) -> Result<Option<Vec<FileType>>, String> {
    let request = pb::LoadGameRequest {
        system: NO_SYSTEM.into(),
        ..Default::default()
    };
    let mut target = cdp.target_client();
    if let Err(e) = target.load_game(request).await {
        match e.code() {
            tonic::Code::Unimplemented => return Ok(None),
            tonic::Code::Unavailable | tonic::Code::Cancelled | tonic::Code::DeadlineExceeded => {
                return Err(cdp::describe(&e));
            }
            // It refuses this one only.
            _ => {}
        }
    }
    let systems = match target.list_systems(pb::ListSystemsRequest {}).await {
        Ok(reply) => reply.into_inner().systems,
        // Every file is offered then.
        Err(_) => Vec::new(),
    };
    Ok(Some(file_types(&systems)))
}

fn file_types(systems: &[pb::SystemEntry]) -> Vec<FileType> {
    systems
        .iter()
        .filter(|s| s.available && !s.extensions.is_empty())
        .map(|s| {
            let extensions: Vec<&str> = s
                .extensions
                .iter()
                .map(|e| e.trim_start_matches('.'))
                .collect();
            let name = s.system.as_ref().map(|s| s.name.as_str()).unwrap_or("");
            FileType::new(format!("{name} games").trim_start(), &extensions)
        })
        .collect()
}

fn change(change: Change, window: &mut Window, cx: &mut App) {
    let Some(cdp) = target::connection(cx) else {
        return;
    };
    let generation = target::generation(cx);
    window
        .spawn(cx, async move |cx| {
            if let Err(e) = changed(change, cdp, generation, cx).await {
                let _ = cx.update(|_, cx| {
                    // One stopped or started meanwhile says for itself what happened.
                    if target::generation(cx) == generation {
                        target::log(cx, format!("[error] {e}"));
                    }
                });
            }
        })
        .detach();
}

/// The whole of it: asks the emulator, the file, the user, then changes. An error is what to tell.
async fn changed(
    change: Change,
    cdp: Cdp,
    generation: u64,
    cx: &mut AsyncWindowContext,
) -> Result<(), String> {
    const GONE: &str = "Studio's window is gone.";
    let asking = cdp.clone();
    let answer = cdp::run(async move {
        tokio::time::timeout(ANSWER_WAIT, ask(asking))
            .await
            .unwrap_or_else(|_| Err("the emulator did not answer".into()))
    })
    .await
    .and_then(|r| r)
    .map_err(|e| format!("Could not change the game: {e}"))?;
    let Some(types) = answer else {
        let _ = cx.update(|_, cx| {
            let emulator = target::console(cx)
                .and_then(|c| c.hello.as_ref())
                .map(|h| h.emulator_name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| "This emulator".into());
            notifications::with_action(
                cx,
                format!(
                    "{emulator} takes its game when it starts: start it again with the other one."
                ),
                "Start Emulator…",
                |window, cx| commands::execute("console.startConfiguration", window, cx),
            );
        });
        return Ok(());
    };
    let path = match change {
        Change::Out => None,
        Change::To(Some(path)) => Some(path),
        Change::To(None) => {
            let picked = cx
                .update(|window, cx| dialogs::open_file(window, cx, "Choose a game", &types))
                .map_err(|_| GONE)?
                .await;
            match picked {
                Some(path) => Some(path),
                None => return Ok(()),
            }
        }
    };
    let name = path.as_ref().map(|p| {
        p.file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    });
    let question = cx
        .update(|window, cx| {
            let playing = running(cx)?;
            let (message, button) = match &name {
                Some(name) => (format!("Change the game to {name}?"), "Change Game"),
                None => (format!("Take {playing} out?"), "Take It Out"),
            };
            Some(dialogs::prompt(
                window,
                cx,
                PromptLevel::Warning,
                &message,
                Some(&format!(
                    "{playing} is running: what it has not saved is lost."
                )),
                &[button, "Cancel"],
            ))
        })
        .map_err(|_| GONE)?;
    if let Some(question) = question
        && question.await != Ok(0)
    {
        return Ok(());
    }
    // The emulator asked about may have been stopped while the questions were open.
    let same = cx.update(|_, cx| target::generation(cx) == generation && target::is_connected(cx));
    if !same.unwrap_or(false) {
        return Err("The emulator was stopped before its game was changed.".into());
    }
    let what = match &name {
        Some(name) => format!("Could not load {name}"),
        None => "Could not take the game out".into(),
    };
    let loaded = cdp::run(async move {
        let mut target = cdp.target_client();
        match path {
            Some(path) => target
                .load_game(pb::LoadGameRequest {
                    path: path.display().to_string(),
                    ..Default::default()
                })
                .await
                .map(|r| r.into_inner().game),
            None => target
                .unload_game(pb::UnloadGameRequest {})
                .await
                .map(|_| None),
        }
    })
    .await
    .map_err(|e| format!("{what}: {e}"))?
    .map_err(|e| format!("{what}: {}", cdp::describe(&e)))?;
    let _ = cx.update(|_, cx| {
        if target::generation(cx) != generation {
            return;
        }
        let said: SharedString = match (loaded, name) {
            (Some(g), Some(name)) if g.title.trim().is_empty() => format!("Loaded {name}.").into(),
            (Some(g), _) => format!("Loaded {}.", g.title.trim()).into(),
            (None, Some(name)) => format!("Loaded {name}.").into(),
            (None, None) => "The game was taken out.".into(),
        };
        target::log(cx, said);
        // An emulator tells of this itself, but need not: without it the last game's labels would stay.
        target::refresh_description(cx);
        target::refresh_status(cx);
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_dialog_offers_what_the_emulator_opens() {
        let system = |name: &str, available, extensions: &[&str]| pb::SystemEntry {
            system: Some(pb::System {
                name: name.into(),
                ..Default::default()
            }),
            available,
            extensions: extensions.iter().map(|e| e.to_string()).collect(),
        };
        let types = file_types(&[
            system("Nintendo DS", true, &[".nds", "srl"]),
            system("Not yet", false, &[".x"]),
            system("No list", true, &[]),
        ]);
        assert_eq!(types, [FileType::new("Nintendo DS games", &["nds", "srl"])]);
    }

    fn load(path: &str, answer: &str, cx: &mut gpui_kit::VisualTestContext) {
        cx.update(|window, cx| {
            dialogs::preset(cx, dialogs::Answer::Button(answer.into()));
            change(Change::To(Some(path.into())), window, cx);
        });
    }

    #[gpui_kit::test]
    fn changes_the_game_and_what_belongs_to_it(cx: &mut gpui_kit::TestAppContext) {
        let server = super::super::fake::Server::start();
        server.attach(cx);
        let places = |cx: &App| -> Vec<u64> {
            target::console(cx)
                .map(|c| {
                    c.breakpoints
                        .iter()
                        .filter_map(|b| Some(b.address.as_ref()?.address))
                })
                .map(Iterator::collect)
                .unwrap_or_default()
        };
        let kept = |cx: &App, game: &str| {
            matches!(target::kept_breakpoints(cx),
                super::super::breakpoints::Kept::Ready { game: g, .. } if g == game)
        };
        server.wait(cx, "game A's breakpoints", |cx| kept(cx, "A"));
        cx.update(|cx| target::add_breakpoint("cpu".into(), 0x100, cx));
        server.wait(cx, "the breakpoint", |cx| places(cx) == [0x100]);

        let window = cx.add_empty_window();
        // Not confirmed: nothing happens.
        load("C:/games/B.nds", "Cancel", window);
        server.wait(window, "the question", |cx| {
            dialogs::last(cx).is_some_and(|d| d.contains("Change the game to B.nds?"))
        });
        assert_eq!(server.loads(), Vec::<String>::new());
        load("C:/games/B.nds", "Change Game", window);
        server.wait(window, "game B, without A's breakpoint", |cx| {
            running(cx).as_deref() == Some("Game B") && kept(cx, "B") && places(cx).is_empty()
        });
        assert_eq!(server.loads(), ["C:/games/B.nds"]);
        load("C:/games/A.nds", "Change Game", window);
        server.wait(window, "game A with its breakpoint", |cx| {
            running(cx).as_deref() == Some("Game A") && places(cx) == [0x100]
        });

        // One it cannot read stays with the game it has.
        load("C:/games/broken.nds", "Change Game", window);
        server.wait(window, "the error", |cx| {
            said(cx).contains("Could not load broken.nds: InvalidArgument: not a game")
        });
        window.update(|_, cx| assert_eq!(running(cx).as_deref(), Some("Game A")));

        window.update(|window, cx| {
            dialogs::preset(cx, dialogs::Answer::Button("Take It Out".into()));
            change(Change::Out, window, cx);
        });
        server.wait(window, "no game", |cx| running(cx).is_none());
        // With none in it there is nothing to ask.
        window.update(|window, cx| {
            change(Change::To(Some("C:/games/B.nds".into())), window, cx);
        });
        server.wait(window, "game B at once", |cx| {
            running(cx).as_deref() == Some("Game B")
        });
    }

    fn said(cx: &App) -> String {
        cx.try_global::<crate::platform::output::Channels>()
            .map(|c| {
                c.channels
                    .iter()
                    .flat_map(|(_, lines)| lines.iter().map(|l| l.to_string()))
                    .collect::<Vec<_>>()
                    .join("\n")
            })
            .unwrap_or_default()
    }

    #[gpui_kit::test]
    fn an_emulator_that_cannot_says_so_before_anything_is_asked(cx: &mut gpui_kit::TestAppContext) {
        let server = super::super::fake::Server::start();
        server.keep_the_game();
        server.attach(cx);
        let window = cx.add_empty_window();
        load("C:/games/B.nds", "Change Game", window);
        server.wait(window, "the answer", |cx| {
            notifications::all(cx)
                .iter()
                .any(|n| n.text.starts_with("Fake takes its game when it starts"))
        });
        assert_eq!(server.loads(), Vec::<String>::new());
        window.update(|_, cx| assert_eq!(dialogs::last(cx), None));
    }
}
