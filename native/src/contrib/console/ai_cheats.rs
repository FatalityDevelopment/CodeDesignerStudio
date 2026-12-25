//! Claude's cheat tools (the old bridge's cheat_* tools): the game's cheat lists as the Cheat Manager keeps them,
//! read a section at a time, searched and changed; codes compiled (raw codes and CDS), converted between the
//! console's formats, and applied through the emulator's cheat engine or written once. Every console's formats
//! are its pack's, so they work wherever Studio does.

use std::fmt::Write as _;

use gpui_kit::App;
use serde_json::{Value, json};

use super::cheats::{self, CdsResult, Cheat, CheatList, ListFile};
use crate::platform::{
    ai_tools::{self, AiTool, Done, Risk, arg, boolean, flag, need, object, string},
    cheats as formats,
};

fn lists(cx: &mut App) -> Vec<ListFile> {
    cheats::ensure_loaded(cx);
    cheats::lists(cx).to_vec()
}

/// The list named (by its file or title, case ignored), else the one the manager shows.
fn list(cx: &mut App, named: Option<&str>) -> Result<ListFile, String> {
    let all = lists(cx);
    match named {
        Some(n) => all
            .into_iter()
            .find(|l| l.file.eq_ignore_ascii_case(n) || l.list.title.eq_ignore_ascii_case(n))
            .ok_or_else(|| format!("No cheat list {n}: cheat_lists lists them.")),
        None => cheats::active(cx)
            .cloned()
            .ok_or_else(|| "This game has no cheat list yet: cheat_add makes one.".into()),
    }
}

fn cheat_text(c: &Cheat) -> String {
    let mut out = format!("[{}] {}\n", if c.enabled { "x" } else { " " }, c.name);
    if let Some(n) = c.notes.as_deref().filter(|n| !n.is_empty()) {
        for line in n.lines() {
            let _ = writeln!(out, "// {line}");
        }
    }
    let _ = writeln!(out, "{}", c.source.trim_end());
    out
}

fn sections(list: &CheatList) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = Vec::new();
    for c in &list.cheats {
        let s = c.section.clone().unwrap_or_default();
        match out.iter_mut().find(|(n, _)| *n == s) {
            Some((_, k)) => *k += 1,
            None => out.push((s, 1)),
        }
    }
    out
}

/// A compile as Claude reads it: the problems, then the codes.
pub fn compile_text(r: &CdsResult) -> String {
    let mut out = String::new();
    for d in &r.diagnostics {
        let _ = writeln!(
            out,
            "{} line {}:{}: {}",
            if d.error { "error" } else { "warning" },
            d.line,
            d.column,
            d.message
        );
    }
    if !r.errors {
        let _ = write!(
            out,
            "{}:\n{}",
            cheats::plural(r.codes.len(), "code"),
            r.codes_text()
        );
    }
    out
}

fn console_formats(cx: &App) -> Vec<formats::CheatFormat> {
    formats::formats(cx, Some(&cheats::console_id(cx)))
}

fn format_named(list: &[formats::CheatFormat], name: &str) -> Option<formats::CheatFormat> {
    let n = name.to_lowercase();
    list.iter()
        .find(|f| {
            f.id.eq_ignore_ascii_case(&n)
                || f.id
                    .split('.')
                    .nth(1)
                    .is_some_and(|s| s.eq_ignore_ascii_case(&n))
                || f.name.eq_ignore_ascii_case(&n)
        })
        .copied()
}

/// A cheat's source: given, or the named cheat's in a list.
fn source_of(cx: &mut App, args: &Value) -> Result<(String, String), String> {
    if let Some(source) = arg(args, "source") {
        let name = arg(args, "name").unwrap_or_else(|| "Claude".into());
        return Ok((name, source));
    }
    let name = need(args, "name").map_err(|_| "Pass source, or the name of a cheat in a list.")?;
    let l = list(cx, arg(args, "list").as_deref())?;
    let c = l
        .list
        .cheats
        .iter()
        .find(|c| c.name.eq_ignore_ascii_case(&name))
        .ok_or_else(|| format!("{} has no cheat named {name}.", l.list.title))?;
    Ok((c.name.clone(), c.source.clone()))
}

fn change_list(
    cx: &mut App,
    named: Option<&str>,
    change: impl FnOnce(&mut CheatList) -> Result<String, String>,
) -> Result<String, String> {
    let mut l = list(cx, named)?;
    let text = change(&mut l.list)?;
    cheats::put_list(cx, &l.file, l.list);
    Ok(text)
}

/// Cheats after @: one goes in by name, with its list.
fn mentions(cx: &App, query: &str) -> Vec<ai_tools::Mention> {
    cheats::lists(cx)
        .iter()
        .flat_map(|l| l.list.cheats.iter().map(move |c| (l, c)))
        .filter(|(_, c)| c.name.to_lowercase().contains(query))
        .take(4)
        .map(|(l, c)| ai_tools::Mention {
            label: c.name.clone(),
            detail: format!("cheat in {}", l.list.title),
            insert: format!("the cheat \"{}\" (list {})", c.name, l.list.title),
        })
        .collect()
}

pub fn register(cx: &mut App) {
    ai_tools::register_mentions(cx, mentions);
    ai_tools::register(
        cx,
        AiTool::sync(
            "cheat_lists",
            Risk::Read,
            "The running game's cheat lists (the Cheat Manager's): each with its sections and how many cheats, how many are ticked, and which list the manager shows. Read a section with cheat_list_get rather than a whole big list.",
            object(json!({}), &[]),
            |_, cx| {
                let all = lists(cx);
                if all.is_empty() {
                    return Ok(format!(
                        "No cheat lists for {} yet: cheat_add makes one.",
                        cheats::game_key(cx)
                    ));
                }
                let shown = cheats::active(cx).map(|l| l.file.clone());
                let mut out = format!("Cheat lists for {}:\n", cheats::game_key(cx));
                for l in &all {
                    let ticked = l.list.cheats.iter().filter(|c| c.enabled).count();
                    let _ = writeln!(
                        out,
                        "{} (file {}){}: {} cheats, {ticked} ticked",
                        l.list.title,
                        l.file,
                        if shown.as_ref() == Some(&l.file) {
                            ", shown"
                        } else {
                            ""
                        },
                        l.list.cheats.len()
                    );
                    for (s, n) in sections(&l.list) {
                        let _ = writeln!(
                            out,
                            "  {}: {n}",
                            if s.is_empty() { "(no section)" } else { &s }
                        );
                    }
                }
                Ok(out)
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "cheat_list_get",
            Risk::Read,
            "A cheat list's cheats as text: [x] ticked or [ ] not, the name, notes as // lines, then the codes or CDS. section limits it to one section; name to cheats whose name contains it.",
            object(
                json!({
                    "list": string("The list's title or file (default the one shown)."),
                    "section": string("Only this section (\"\" for cheats in none)."),
                    "name": string("Only cheats whose name contains this."),
                }),
                &[],
            ),
            |args, cx| {
                let l = list(cx, arg(args, "list").as_deref())?;
                let section = args.get("section").and_then(Value::as_str);
                let name = arg(args, "name").map(|n| n.to_lowercase());
                let mut out = format!("{}\n", l.list.title);
                let mut last: Option<String> = None;
                let mut shown = 0;
                for c in &l.list.cheats {
                    let s = c.section.clone().unwrap_or_default();
                    if section.is_some_and(|want| !want.trim().eq_ignore_ascii_case(&s)) {
                        continue;
                    }
                    if name
                        .as_ref()
                        .is_some_and(|n| !c.name.to_lowercase().contains(n))
                    {
                        continue;
                    }
                    if last.as_ref() != Some(&s) && !s.is_empty() {
                        let _ = writeln!(out, "\n## {s}");
                    }
                    last = Some(s);
                    let _ = write!(out, "\n{}", cheat_text(c));
                    shown += 1;
                }
                if shown == 0 {
                    return Ok(format!("No cheat in {} matches.", l.list.title));
                }
                Ok(out)
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "cheat_search",
            Risk::Read,
            "Searches every cheat list of the game: names, sections, notes and code text containing the words (case ignored). Answers where each is; read it with cheat_list_get.",
            object(json!({ "query": string("What to look for.") }), &["query"]),
            |args, cx| {
                let q = need(args, "query")?.to_lowercase();
                let mut hits = Vec::new();
                for l in lists(cx) {
                    for c in &l.list.cheats {
                        let text = format!(
                            "{} {} {} {}",
                            c.name,
                            c.section.as_deref().unwrap_or_default(),
                            c.notes.as_deref().unwrap_or_default(),
                            c.source
                        )
                        .to_lowercase();
                        if text.contains(&q) {
                            hits.push(format!(
                                "{} › {}{} ({} lines){}",
                                l.list.title,
                                c.section
                                    .as_deref()
                                    .map(|s| format!("{s} › "))
                                    .unwrap_or_default(),
                                c.name,
                                c.source.lines().count(),
                                if c.enabled { ", ticked" } else { "" }
                            ));
                        }
                    }
                }
                if hits.is_empty() {
                    return Ok("No cheat matches.".into());
                }
                let n = hits.len();
                hits.truncate(100);
                Ok(format!("{n} found:\n{}", hits.join("\n")))
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::new(
            "cheat_compile",
            Risk::Read,
            "Compiles a cheat as the Cheat Manager does: raw codes, a device format (CodeBreaker, Action Replay... turned to raw) or Code Designer Script for the running console. Answers the problems with their lines, else the raw codes. Changes nothing.",
            object(
                json!({ "source": string("The codes or CDS.") }),
                &["source"],
            ),
            |args, cx, done: Done| {
                let Some(source) = arg(&args, "source") else {
                    return done(Err("Pass source.".into()), cx);
                };
                cheats::compile(cx, source, move |r, cx| {
                    let text = compile_text(&r);
                    done(if r.errors { Err(text) } else { Ok(text) }, cx)
                });
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::new(
            "cheat_add",
            Risk::Write,
            "Adds a cheat to a list (made when the game has none), after compiling it: one that does not compile is not added. Replaces a cheat of the same name in that list.",
            object(
                json!({
                    "name": string("The cheat's name."),
                    "source": string("Its codes or CDS."),
                    "section": string("The section it goes under."),
                    "notes": string("What it does and how it was found."),
                    "enabled": boolean("Ticked (default false)."),
                    "list": string("The list's title or file (default the one shown; a list by this title is made when none has it)."),
                }),
                &["name", "source"],
            ),
            |args, cx, done: Done| {
                let (Some(name), Some(source)) = (arg(&args, "name"), arg(&args, "source")) else {
                    return done(Err("Pass name and source.".into()), cx);
                };
                cheats::compile(cx, source.clone(), move |r, cx| {
                    if r.errors {
                        return done(Err(format!("Not added: {}", compile_text(&r))), cx);
                    }
                    let named = arg(&args, "list");
                    if let Some(n) = &named
                        && list(cx, Some(n)).is_err()
                    {
                        cheats::create_list(cx, n);
                    }
                    if lists(cx).is_empty() {
                        cheats::create_list(cx, "Cheats");
                    }
                    let cheat = Cheat {
                        name: name.clone(),
                        section: arg(&args, "section"),
                        enabled: flag(&args, "enabled").unwrap_or(false),
                        source,
                        notes: arg(&args, "notes"),
                    };
                    let codes = r.codes.len();
                    let result = change_list(cx, named.as_deref(), move |l| {
                        let replaced = l
                            .cheats
                            .iter()
                            .position(|c| c.name.eq_ignore_ascii_case(&name));
                        let title = l.title.clone();
                        match replaced {
                            Some(i) => l.cheats[i] = cheat,
                            None => l.cheats.push(cheat),
                        }
                        Ok(format!(
                            "{} {name} in {title} ({}).",
                            if replaced.is_some() {
                                "Replaced"
                            } else {
                                "Added"
                            },
                            cheats::plural(codes, "code")
                        ))
                    });
                    done(result, cx)
                });
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "cheat_edit",
            Risk::Write,
            "Changes a cheat in a list: tick or untick it (enabled), rename it, move it to a section, change its notes or codes. Give only what changes.",
            object(
                json!({
                    "name": string("The cheat's name now."),
                    "list": string("The list's title or file (default the one shown)."),
                    "enabled": boolean("Tick (true) or untick (false)."),
                    "new_name": string("Its new name."),
                    "section": string("Its section (\"\" for none)."),
                    "notes": string("Its notes."),
                    "source": string("Its codes or CDS."),
                }),
                &["name"],
            ),
            |args, cx| {
                let name = need(args, "name")?;
                let a = args.clone();
                change_list(cx, arg(args, "list").as_deref(), move |l| {
                    let title = l.title.clone();
                    let c = l
                        .cheats
                        .iter_mut()
                        .find(|c| c.name.eq_ignore_ascii_case(&name))
                        .ok_or_else(|| format!("{title} has no cheat named {name}."))?;
                    if let Some(e) = flag(&a, "enabled") {
                        c.enabled = e;
                    }
                    if let Some(n) = arg(&a, "new_name") {
                        c.name = n;
                    }
                    if let Some(s) = a.get("section").and_then(Value::as_str) {
                        c.section = Some(s.trim().to_owned()).filter(|s| !s.is_empty());
                    }
                    if let Some(n) = a.get("notes").and_then(Value::as_str) {
                        c.notes = Some(n.to_owned()).filter(|n| !n.is_empty());
                    }
                    if let Some(s) = arg(&a, "source") {
                        c.source = s;
                    }
                    Ok(format!("Changed {} in {title}.", c.name))
                })
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "cheat_delete",
            Risk::Write,
            "Removes a cheat from a list.",
            object(
                json!({
                    "name": string("The cheat's name."),
                    "list": string("The list's title or file (default the one shown)."),
                }),
                &["name"],
            ),
            |args, cx| {
                let name = need(args, "name")?;
                change_list(cx, arg(args, "list").as_deref(), move |l| {
                    let before = l.cheats.len();
                    l.cheats.retain(|c| !c.name.eq_ignore_ascii_case(&name));
                    if l.cheats.len() == before {
                        return Err(format!("{} has no cheat named {name}.", l.title));
                    }
                    Ok(format!("Removed {name} from {}.", l.title))
                })
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::new(
            "cheat_apply",
            Risk::Write,
            "Applies a cheat to the running game: given codes or CDS (source), or a cheat of a list by name. mode engine (default) has the emulator's cheat engine apply it every frame under engine_name until cheat_stop; mode once writes its plain writes to memory one time.",
            object(
                json!({
                    "source": string("The codes or CDS."),
                    "name": string("A cheat in a list to apply instead of source."),
                    "list": string("That cheat's list (default the one shown)."),
                    "mode": { "type": "string", "enum": ["engine", "once"], "description": "engine (every frame) or once." },
                    "engine_name": string("The name the engine holds it under (default the cheat's name, or Claude)."),
                }),
                &[],
            ),
            |args, cx, done: Done| {
                let (name, source) = match source_of(cx, &args) {
                    Ok(s) => s,
                    Err(e) => return done(Err(e), cx),
                };
                let once = arg(&args, "mode").as_deref() == Some("once");
                let engine_name = arg(&args, "engine_name").unwrap_or(name);
                cheats::compile(cx, source, move |r, cx| {
                    if r.errors {
                        return done(Err(compile_text(&r)), cx);
                    }
                    let codes = r.code_list();
                    if once {
                        cheats::send_once(cx, codes, done);
                    } else {
                        cheats::send_to_engine(
                            cx,
                            engine_name.clone(),
                            vec![codes],
                            move |res, cx| {
                                done(
                                    res.map(|t| format!("{t} Under the name {engine_name}.")),
                                    cx,
                                )
                            },
                        );
                    }
                });
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::new(
            "cheat_stop",
            Risk::Write,
            "Stops the emulator's cheat engine applying what it holds under a name (cheat_apply's engine_name).",
            object(
                json!({ "engine_name": string("The name.") }),
                &["engine_name"],
            ),
            |args, cx, done: Done| {
                let Some(name) = arg(&args, "engine_name") else {
                    return done(Err("Pass engine_name.".into()), cx);
                };
                cheats::send_to_engine(cx, name.clone(), Vec::new(), move |r, cx| {
                    done(
                        r.map(|_| format!("The engine no longer applies {name}.")),
                        cx,
                    )
                });
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "cheat_formats",
            Risk::Read,
            "The cheat code formats of the running console (raw, and its devices': CodeBreaker, GameShark, Action Replay...), with the options some need. cheat_convert takes these ids.",
            object(json!({}), &[]),
            |_, cx| {
                let list = console_formats(cx);
                if list.is_empty() {
                    return Ok(format!("{} has no cheat formats.", cheats::console_id(cx)));
                }
                let mut out = String::new();
                for f in &list {
                    let _ = write!(out, "{}  {}", f.id, f.name);
                    if f.raw {
                        out.push_str(" (raw)");
                    }
                    if !f.description.is_empty() {
                        let _ = write!(out, ": {}", f.description);
                    }
                    for o in f.options {
                        let _ = write!(out, "\n    option {}: {}", o.id, o.label);
                    }
                    out.push('\n');
                }
                Ok(out)
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "cheat_convert",
            Risk::Read,
            "Converts codes between the console's formats (cheat_formats): from is found by itself when left out. Options some formats need go in options ({\"key\": 0x1234}).",
            object(
                json!({
                    "codes": string("The codes."),
                    "to": string("The format to convert to: an id from cheat_formats (ps2.cb7), its short id (cb7) or its name."),
                    "from": string("The format they are in (default: detected)."),
                    "options": { "type": "object", "description": "Option values by id: numbers or booleans." },
                }),
                &["codes", "to"],
            ),
            |args, cx| {
                let codes = need(args, "codes")?;
                let list = console_formats(cx);
                let to_name = need(args, "to")?;
                let to = format_named(&list, &to_name)
                    .ok_or_else(|| format!("No format {to_name}: cheat_formats lists them."))?;
                let from = match arg(args, "from") {
                    Some(n) => format_named(&list, &n).ok_or_else(|| format!("No format {n}."))?,
                    None => formats::detect(&list, &codes)
                        .or_else(|| list.iter().find(|f| f.raw).copied())
                        .ok_or("The codes' format could not be told: pass from.")?,
                };
                let mut values = formats::OptionValues::new();
                if let Some(o) = args.get("options").and_then(Value::as_object) {
                    for (k, v) in o {
                        let value = match v {
                            Value::Bool(b) => formats::OptionValue::Bool(*b),
                            Value::Number(n) => {
                                formats::OptionValue::Number(n.as_u64().unwrap_or(0) as u32)
                            }
                            Value::String(s) => formats::OptionValue::Number(
                                ai_tools::parse_hex(s).unwrap_or(0) as u32,
                            ),
                            _ => continue,
                        };
                        values.insert(k.clone(), value);
                    }
                }
                let out = formats::convert(&codes, &from, &to, &values)?;
                Ok(format!("{} to {}:\n{out}", from.name, to.name))
            },
        ),
    );
}
