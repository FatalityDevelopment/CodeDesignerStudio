//! Claude's way into Studio as a whole (the old bridge's cd_session_init and its tools): what Studio has open now,
//! and Studio's own tools run without their views: test a code on the game, build a mod menu, check cheats for
//! conflicts, port cheats between versions of a game, find free memory, and name functions from signature sets.

use std::fmt::Write as _;

use gpui_kit::{App, AsyncApp};
use serde_json::{Value, json};

use super::{
    cheat_porter, cheats,
    cheats::{CdsResult, Cheat},
    conflicts, hook_wizard, joker, label_sets, mod_menu, signature_view, signatures, struct_finder,
    structs, target, test_run, test_runner,
};
use crate::platform::ai_tools::{
    self, AiTool, Done, Risk, address, arg, array, boolean, need, object, string,
};

fn game_line(cx: &App) -> String {
    let Some(d) = target::description(cx) else {
        return "No emulator is connected.".into();
    };
    let system = d
        .system
        .as_ref()
        .map(|s| s.name.clone())
        .unwrap_or_default();
    match d.game.as_ref() {
        Some(g) => format!(
            "{system}: {} ({}{})",
            g.title,
            if g.serial.is_empty() {
                "no serial"
            } else {
                &g.serial
            },
            if g.region.is_empty() {
                String::new()
            } else {
                format!(", {}", g.region)
            }
        ),
        None => format!("{system}: no game loaded."),
    }
}

/// What Studio has now, as studio_status answers it.
pub fn status(cx: &mut App) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "{}", game_line(cx));
    if let Some(c) = target::console(cx) {
        let run = match &c.paused {
            Some(p) => {
                let pcs: Vec<String> = p
                    .pcs
                    .iter()
                    .map(|(cpu, pc)| format!("{cpu} {pc:08X}"))
                    .collect();
                format!("paused ({})", pcs.join(", "))
            }
            None if target::is_connected(cx) => "running".into(),
            None => format!("{:?}", c.state).to_lowercase(),
        };
        let _ = writeln!(
            out,
            "Emulator: {} ({run})",
            if c.name.is_empty() { "none" } else { &c.name }
        );
        if let Some(d) = target::description(cx) {
            let cpus: Vec<String> = d
                .cpus
                .iter()
                .map(|c| format!("{} ({}, code in {})", c.id, c.isa, c.code_space))
                .collect();
            let _ = writeln!(out, "CPUs: {}", cpus.join("; "));
            let _ = writeln!(out, "Can: {}", d.capabilities.join(", "));
        }
    }
    label_sets::follow_game(cx);
    if let Some(s) = label_sets::sets(cx) {
        let total: usize = s.sets.iter().map(|x| x.entries.len()).sum();
        let _ = writeln!(
            out,
            "Labels: {} sets, {total} labels; new ones go in {}.",
            s.sets.len(),
            label_sets::active_set(cx)
                .map(|a| a.set_name.as_str())
                .unwrap_or(label_sets::DEFAULT_SET)
        );
    }
    cheats::ensure_loaded(cx);
    let lists = cheats::lists(cx);
    let count: usize = lists.iter().map(|l| l.list.cheats.len()).sum();
    let _ = writeln!(out, "Cheats: {} lists, {count} cheats.", lists.len());
    if let Some(folder) = crate::contrib::files::folder(cx) {
        let _ = writeln!(out, "Open folder: {}", folder.display());
    }
    let reports = super::ai_progress::names(cx);
    if reports.is_empty() {
        out.push_str(
            "Progress: none saved for this game (progress_save keeps notes for the next chat).\n",
        );
    } else {
        let _ = writeln!(
            out,
            "Progress kept from earlier chats: {} (read with progress_get).",
            reports.join(", ")
        );
    }
    out
}

/// Where states saved before Claude changes the game go (the newest few are kept).
fn states_folder() -> std::path::PathBuf {
    std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        .join("CodeDesignerStudio")
        .join("states")
        .join("before-claude")
}

/// Saves the game's state before Claude changes it (`ai_tools::save_game`).
fn save_game(cx: &mut App, done: ai_tools::Saved) {
    let Some(conn) = target::connection(cx).filter(|_| target::has_capability(cx, "state.save"))
    else {
        return done(None, cx);
    };
    let folder = states_folder();
    let _ = std::fs::create_dir_all(&folder);
    // The newest 10 are kept.
    let mut old: Vec<std::path::PathBuf> = std::fs::read_dir(&folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .collect();
    old.sort();
    for p in old.iter().rev().skip(9) {
        let _ = std::fs::remove_file(p);
    }
    let path = folder.join(format!("{}.state", super::snapshots::now_ms()));
    let file = path.display().to_string();
    let task = super::cdp::run(async move {
        conn.state_client()
            .save(super::cdp::pb::SaveStateRequest {
                target: Some(super::cdp::pb::save_state_request::Target::Path(file)),
                with_screenshot: false,
            })
            .await
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let ok = matches!(task.await, Ok(Ok(_)));
        cx.update(|cx| done(ok.then_some(path), cx));
    })
    .detach();
}

fn load_game(cx: &mut App, path: std::path::PathBuf, done: Done) {
    let Some(conn) = target::connection(cx) else {
        return done(Err("No emulator is connected.".into()), cx);
    };
    let file = path.display().to_string();
    let task = super::cdp::run(async move {
        conn.state_client()
            .load(super::cdp::pb::LoadStateRequest {
                source: Some(super::cdp::pb::load_state_request::Source::Path(file)),
            })
            .await
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let r = match task.await {
            Ok(Ok(_)) => Ok("Loaded the state from before Claude changed the game.".to_owned()),
            Ok(Err(s)) => Err(super::cdp::describe(&s)),
            Err(e) => Err(e),
        };
        cx.update(|cx| {
            target::refresh_status(cx);
            done(r, cx)
        });
    })
    .detach();
}

/// Opens the chat and asks Claude `prompt`.
pub fn ask_claude(prompt: String, window: &mut gpui_kit::Window, cx: &mut App) {
    crate::platform::commands::execute_with(
        "workbench.action.chat.open",
        Some(prompt.into()),
        window,
        cx,
    );
}

/// The game and where the emulator is, for the context sent with each chat message.
pub fn context(cx: &App) -> Option<String> {
    let d = target::description(cx)?;
    let mut line = game_line(cx);
    let c = target::console(cx)?;
    match &c.paused {
        Some(p) => {
            let at: Vec<String> = p
                .pcs
                .iter()
                .map(|(cpu, pc)| {
                    let space = d
                        .cpus
                        .iter()
                        .find(|c| &c.id == cpu)
                        .map(|c| c.code_space.as_str())
                        .unwrap_or_default();
                    let mapped = super::labels::label_address(d, space, *pc);
                    let name = super::labels::labels(cx)
                        .and_then(|l| l.near(space, mapped, 0x10000))
                        .map(|(l, o)| format!(" {}", super::labels::label_text(l, o)))
                        .unwrap_or_default();
                    format!("{cpu} {pc:08X}{name}")
                })
                .collect();
            line.push_str(&format!(". Paused at {}", at.join(", ")));
            if !p.message.is_empty() {
                line.push_str(&format!(" ({})", p.message));
            }
        }
        None => line.push_str(". Running"),
    }
    Some(line)
}

/// Compiles each cheat in turn; `done` gets each name with its result.
fn compile_all(
    cx: &mut App,
    cheats: Vec<Cheat>,
    done: impl FnOnce(Vec<(String, CdsResult)>, &mut App) + 'static,
) {
    type Found = Vec<(String, CdsResult)>;
    type Then = Box<dyn FnOnce(Found, &mut App)>;
    fn step(cx: &mut App, mut rest: std::vec::IntoIter<Cheat>, mut found: Found, done: Then) {
        let Some(c) = rest.next() else {
            return done(found, cx);
        };
        cheats::compile(cx, c.source.clone(), move |r, cx| {
            found.push((c.name, r));
            step(cx, rest, found, done);
        });
    }
    step(cx, cheats.into_iter(), Vec::new(), Box::new(done));
}

fn read_file(path: &str) -> Result<Vec<u8>, String> {
    std::fs::read(path).map_err(|e| format!("{path}: {e}"))
}

pub fn register(cx: &mut App) {
    ai_tools::register_context(cx, context);
    ai_tools::register_game_states(cx, save_game, load_game);
    ai_tools::register(
        cx,
        AiTool::sync(
            "studio_status",
            Risk::Read,
            "Start here: what Code Designer Studio has now. The console and game, the emulator (running, or paused and where), its CPUs and what its debugger can do, the label sets and cheat lists for the game, the open folder, and the progress notes kept from earlier chats.",
            object(json!({}), &[]),
            |_, cx| Ok(status(cx)),
        ),
    );
    ai_tools::register(
        cx,
        AiTool::new(
            "tool_test_run",
            Risk::Write,
            "Runs a few MIPS instructions on the running PS2 game and checks what they did (the Code Test Run): pauses it, keeps its memory and registers, writes the code at at (free memory), sets setup, runs to the end, judges checks, puts everything back and resumes. setup is lines such as \"a0 = 5\" or \"[000A0000] = 1\"; checks are lines such as \"v0 == 42\" or \"[000A0000] != 0\" (==, !=, <, >).",
            object(
                json!({
                    "code": string("The instructions, CDS syntax, one a line (no address line)."),
                    "at": string("Where to put them, hex: free memory (tool_free_space finds some), a multiple of 4."),
                    "setup": string("Registers and memory before, a line each: a0 = 5, [000A0000] = 1."),
                    "checks": string("What should hold after, a line each: v0 == 42, [000A0000] != 0."),
                }),
                &["code", "at"],
            ),
            |args, cx, done: Done| {
                let prepared = (|| {
                    let at = address(&args, "at")? as u32;
                    if !at.is_multiple_of(4) {
                        return Err("at must be a multiple of 4.".to_owned());
                    }
                    let setup = test_run::parse_setup(&arg(&args, "setup").unwrap_or_default())?;
                    let checks = test_run::parse_checks(&arg(&args, "checks").unwrap_or_default())?;
                    Ok((at, need(&args, "code")?, setup, checks))
                })();
                let (at, code, setup, checks) = match prepared {
                    Ok(p) => p,
                    Err(e) => return done(Err(e), cx),
                };
                test_runner::test(cx, at, code, setup, checks, move |r, cx| {
                    done(r.map(|r| test_runner::report_text(&r)), cx)
                });
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::new(
            "tool_free_space",
            Risk::Read,
            "Runs of unused (zero) memory in the running PS2 game's EE RAM, 1 KB or more, largest first: where a test, a hook or a mod menu's flags can go.",
            object(json!({}), &[]),
            |_, cx, done: Done| {
                hook_wizard::free_space(cx, move |runs, cx| {
                    done(
                        runs.map(|runs| {
                            runs.iter()
                                .map(|r| format!("{:08X}  {} bytes", r.address, r.length))
                                .collect::<Vec<_>>()
                                .join("\n")
                        }),
                        cx,
                    )
                });
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "tool_mod_menu",
            Risk::Read,
            "Builds a mod menu (the Mod-Menu Builder): cheats turned on and off in the game with controller buttons, as one plain raw-code cheat. Hold the modifier and press a cheat's button to turn it on, add Select to turn it off. Answers the codes and the button guide; cheat_add keeps them.",
            object(
                json!({
                    "pad": string("The pad word's address, hex (controller.joker, or found with a scan)."),
                    "flags": string("Free memory for the on/off flags, a word per cheat, hex."),
                    "modifier": array("Buttons held for the menu: l1, r1, start.", string("A button.")),
                    "items": array(
                        "The cheats, at most 12, each given the next button (up, down, left, right, triangle, circle, cross, square, l2, r2, l3, r3).",
                        object(json!({ "name": string("Its name."), "codes": string("Its raw codes, a line each.") }), &["name", "codes"]),
                    ),
                    "pressed_high": boolean("The game's pad word reads 1 for a pressed button (default: 0, the hardware's way)."),
                    "swapped": boolean("The pad word's two bytes are swapped."),
                }),
                &["pad", "flags", "modifier", "items"],
            ),
            |args, _| {
                let items = args
                    .get("items")
                    .and_then(Value::as_array)
                    .ok_or("Pass items.")?
                    .iter()
                    .map(|i| mod_menu::Item {
                        name: arg(i, "name").unwrap_or_default(),
                        codes: arg(i, "codes")
                            .unwrap_or_default()
                            .lines()
                            .map(str::trim)
                            .filter(|l| !l.is_empty())
                            .map(str::to_owned)
                            .collect(),
                    })
                    .collect();
                let modifier: Vec<String> = args
                    .get("modifier")
                    .and_then(Value::as_array)
                    .map(|m| {
                        m.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_lowercase)
                            .collect()
                    })
                    .unwrap_or_default();
                if let Some(bad) = modifier
                    .iter()
                    .find(|m| !mod_menu::MODIFIERS.contains(&m.as_str()))
                {
                    return Err(format!("{bad} cannot be a modifier: use l1, r1 or start."));
                }
                let menu = mod_menu::Menu {
                    pad: address(args, "pad")? as u32,
                    enc: joker::Encoding {
                        high: ai_tools::flag(args, "pressed_high").unwrap_or(false),
                        swap: ai_tools::flag(args, "swapped").unwrap_or(false),
                    },
                    modifier,
                    flags: address(args, "flags")? as u32,
                    items,
                };
                let codes = mod_menu::codes(&menu)?;
                Ok(format!(
                    "{}\n\nCodes:\n{}",
                    mod_menu::guide(&menu),
                    mod_menu::text(&codes)
                ))
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::new(
            "tool_check_conflicts",
            Risk::Read,
            "Checks a cheat list's ticked cheats for ones that write the same memory (the Cheat Manager's Check Conflicts).",
            object(
                json!({ "list": string("The list's title or file (default the one shown).") }),
                &[],
            ),
            |args, cx, done: Done| {
                cheats::ensure_loaded(cx);
                let named = arg(&args, "list");
                let all = cheats::lists(cx).to_vec();
                let found = match &named {
                    Some(n) => all.into_iter().find(|l| {
                        l.file.eq_ignore_ascii_case(n) || l.list.title.eq_ignore_ascii_case(n)
                    }),
                    None => cheats::active(cx).cloned(),
                };
                let Some(l) = found else {
                    return done(
                        Err("No such cheat list: cheat_lists lists them.".into()),
                        cx,
                    );
                };
                let ticked: Vec<Cheat> = l
                    .list
                    .cheats
                    .into_iter()
                    .filter(|c| c.enabled && !c.source.trim().is_empty())
                    .collect();
                compile_all(cx, ticked, move |results, cx| {
                    let mut writes = Vec::new();
                    for (name, r) in results {
                        if r.errors {
                            return done(
                                Err(format!("{name} does not compile, so nothing was checked.")),
                                cx,
                            );
                        }
                        writes.push((name, conflicts::writes(&r.code_list(), 0x01ff_ffff)));
                    }
                    let pointers = writes.iter().filter(|(_, w)| w.pointers > 0).count();
                    let pairs = conflicts::find(&writes);
                    done(Ok(conflicts::summary(&pairs, pointers, writes.len())), cx)
                });
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::new(
            "tool_port_cheats",
            Risk::Read,
            "Ports PS2 raw codes from one version of a game to another (the Cheat Porter): finds the code each address points at in the first version's memory dump, and where that code is in the second's. Answers each line ported, with how sure it is.",
            object(
                json!({
                    "codes": string("Raw codes, with the cheats' names on their own lines."),
                    "from_dump": string("A memory dump (EE RAM, 32 MB) of the version the codes are for: a file path."),
                    "to_dump": string("A dump of the version to port them to."),
                }),
                &["codes", "from_dump", "to_dump"],
            ),
            |args, cx, done: Done| {
                let prepared = (|| {
                    Ok::<_, String>((
                        need(&args, "codes")?,
                        need(&args, "from_dump")?,
                        need(&args, "to_dump")?,
                    ))
                })();
                let (codes, from, to) = match prepared {
                    Ok(p) => p,
                    Err(e) => return done(Err(e), cx),
                };
                let task = cx.background_executor().spawn(async move {
                    let source = read_file(&from)?;
                    let target = read_file(&to)?;
                    let blocks = cheat_porter::parse_cheat_blocks(&codes);
                    if blocks.is_empty() {
                        return Err("No raw codes were found in codes.".to_owned());
                    }
                    let result = cheat_porter::port_cheats(&source, &target, &blocks, |_, _| {});
                    let found = result.lines.iter().filter(|l| l.found).count();
                    let mut out = format!("{found} of {} lines ported.\n\n", result.lines.len());
                    out.push_str(&cheat_porter::ported_text(&blocks, &result.lines));
                    let unsure: Vec<String> = result
                        .lines
                        .iter()
                        .filter(|l| !l.found || l.ambiguous || l.confidence < 70)
                        .map(|l| {
                            format!(
                                "{}: {} ({}%{})",
                                l.name,
                                l.original,
                                l.confidence,
                                l.note
                                    .as_deref()
                                    .map(|n| format!(", {n}"))
                                    .unwrap_or_default()
                            )
                        })
                        .collect();
                    if !unsure.is_empty() {
                        let _ = write!(out, "\n\nCheck these:\n{}", unsure.join("\n"));
                    }
                    Ok(out)
                });
                cx.spawn(async move |cx: &mut AsyncApp| {
                    let r = task.await;
                    cx.update(|cx| done(r, cx));
                })
                .detach();
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "tool_signature_sets",
            Risk::Read,
            "The function signature sets Studio has (made from games whose functions are named), with how many functions each holds. tool_signature_search finds them in the running game.",
            object(json!({}), &[]),
            |_, _| {
                let sets = signature_view::read_sets();
                if sets.is_empty() {
                    return Ok("No signature sets yet: make one in Function Signatures from a game with named functions.".into());
                }
                Ok(sets
                    .iter()
                    .map(|(path, s)| match s {
                        Ok(s) => format!(
                            "{}: {} functions, from {}",
                            s.name,
                            s.signatures.len(),
                            s.from
                        ),
                        Err(e) => format!("{}: unreadable ({e})", path.display()),
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::new(
            "tool_signature_search",
            Risk::Read,
            "Finds a signature set's functions in the running PS2 game's memory: those found in exactly one place, with the address to name (label_add_batch names them).",
            object(json!({ "set": string("The set's name.") }), &["set"]),
            |args, cx, done: Done| {
                let name = arg(&args, "set").unwrap_or_default();
                let set = signature_view::read_sets()
                    .into_iter()
                    .filter_map(|(_, s)| s.ok())
                    .find(|s| s.name.eq_ignore_ascii_case(&name));
                let Some(set) = set else {
                    return done(
                        Err(format!(
                            "No signature set {name}: tool_signature_sets lists them."
                        )),
                        cx,
                    );
                };
                hook_wizard::read_ee_ram(cx, move |read, cx| {
                    let (base, data) = match read {
                        Ok(r) => r,
                        Err(e) => return done(Err(e), cx),
                    };
                    let task = cx
                        .background_executor()
                        .spawn(async move { signatures::find(&set.signatures, base, &data) });
                    cx.spawn(async move |cx: &mut AsyncApp| {
                        let found = task.await;
                        let mut out = String::new();
                        let unique: Vec<_> = found.iter().filter(|m| m.places == 1).collect();
                        let _ = writeln!(
                            out,
                            "{} found once; {} in more than one place.",
                            unique.len(),
                            found.len() - unique.len()
                        );
                        for m in unique {
                            let _ = writeln!(out, "  {:08X}  {}", m.address, m.name);
                        }
                        cx.update(|cx| done(Ok(out), cx));
                    })
                    .detach();
                });
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::new(
            "tool_struct_find",
            Risk::Read,
            "Works out a game object's fields from how its code uses it (the Struct Finder): watches its memory while the PS2 game runs for some seconds, then answers each field's offset, size, type (float, pointer, flag...), reads and writes, the values seen and the instructions that touched it, and a C struct. Play the part of the game that uses the object meanwhile.",
            object(
                json!({
                    "address": string("The object's address, hex."),
                    "size": string("Bytes to watch, hex (up to 10000)."),
                    "seconds": ai_tools::number("How long to watch (default 10, at most 60)."),
                    "name": string("The struct's name in the C answer."),
                }),
                &["address", "size"],
            ),
            |args, cx, done: Done| {
                let prepared = (|| {
                    let base = address(&args, "address")? as u32;
                    let size = address(&args, "size")? as u32;
                    if !(1..=0x10000).contains(&size) {
                        return Err("size is 1 to 10000 (hex).".to_owned());
                    }
                    let conn = target::connection(cx)
                        .ok_or("Start the game: the object is watched while it plays.")?;
                    if !target::has_capability(cx, "trace.access") {
                        return Err("This emulator cannot trace memory accesses.".to_owned());
                    }
                    if target::is_paused(cx) {
                        return Err(
                            "Resume the game: nothing touches the object while it is paused."
                                .to_owned(),
                        );
                    }
                    Ok((conn, base, size))
                })();
                let (conn, base, size) = match prepared {
                    Ok(p) => p,
                    Err(e) => return done(Err(e), cx),
                };
                let seconds = ai_tools::count(&args, "seconds", 10).clamp(1, 60);
                let name = arg(&args, "name").unwrap_or_else(|| "Object".into());
                cx.spawn(async move |cx: &mut AsyncApp| {
                    let result = struct_finder::trace_fields(cx, conn, base, size, seconds, |_| {}).await;
                    let text = result.map(|(records, fields)| {
                        if fields.is_empty() {
                            return format!("Nothing touched {base:08X}-{:08X} in {seconds} s ({records} accesses): play the part of the game that uses it, or check the address.", base + size - 1);
                        }
                        let mut out = format!("{} fields from {records} accesses:\n", fields.len());
                        for f in &fields {
                            let values: Vec<String> = f.values.iter().map(|v| structs::value_text(f.kind, *v)).collect();
                            let _ = writeln!(
                                out,
                                "  +{:04X} {:?} {} bytes  {} reads, {} writes  values {}{}  by {}",
                                f.offset,
                                f.kind,
                                f.size,
                                f.reads,
                                f.writes,
                                values.join(", "),
                                if f.distinct > f.values.len() { format!(" ({} distinct)", f.distinct) } else { String::new() },
                                f.pcs.iter().map(|p| format!("{p:08X}")).collect::<Vec<_>>().join(" ")
                            );
                        }
                        out.push('\n');
                        out.push_str(&structs::c_struct(&name, base, size, &fields));
                        if let Some(game) = cx.update(|cx| super::patches::game(cx)) {
                            let _ = write!(out, "\nGame: {game}");
                        }
                        out
                    });
                    cx.update(|cx| done(text, cx));
                })
                .detach();
            },
        )
        .exclusive(),
    );
}
