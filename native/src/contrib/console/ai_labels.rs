//! Claude's label tools (the old bridge's label_* tools): the game's label sets as the Label Manager keeps them,
//! searched, read and written, and what any address is called (symbols, modules and the sets together). Work for
//! every console: a set made here is for the console's code space.

use std::fmt::Write as _;

use gpui_kit::App;
use serde_json::{Value, json};

use super::{
    label_sets::{self, LabelEntry, LabelSetData},
    labels, target,
};
use crate::platform::ai_tools::{
    self, AiTool, Risk, address, arg, array, count, need, number, object, string,
};

/// The space labels are for on this console: its first CPU's code space.
pub fn code_space(cx: &App) -> String {
    target::description(cx)
        .and_then(|d| d.cpus.first())
        .map(|c| c.code_space.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| label_sets::EE_SPACE.into())
}

fn sets(cx: &mut App) -> Vec<LabelSetData> {
    label_sets::follow_game(cx);
    label_sets::sets(cx)
        .map(|s| s.sets.clone())
        .unwrap_or_default()
}

/// The set a label goes in: the one named, else the chosen one when it can be written, else "user".
fn writable(cx: &mut App, named: Option<String>) -> Result<String, String> {
    let all = sets(cx);
    let name = named.unwrap_or_else(|| match label_sets::active_set(cx) {
        Some(s) if !s.locked() => s.set_name.clone(),
        _ => label_sets::default_set(&code_space(cx)),
    });
    match all.iter().find(|s| s.set_name == name) {
        Some(s) if s.locked() => Err(format!(
            "{name} is a built-in set and cannot be changed: pass another set."
        )),
        _ => Ok(name),
    }
}

fn line(e: &LabelEntry, set: &str) -> String {
    let mut out = format!("{}  {}", e.address, e.name);
    if e.type_name() != "Address" {
        let _ = write!(out, "  [{}]", e.type_name());
    }
    if let Some(v) = &e.value_type {
        let _ = write!(out, "  {v}");
    }
    let _ = write!(out, "  ({set})");
    if let Some(c) = e.comment.as_deref().filter(|c| !c.is_empty()) {
        let _ = write!(out, "  // {c}");
    }
    out
}

fn entry(v: &Value) -> Result<LabelEntry, String> {
    let at = address(v, "address")?;
    let name = need(v, "name")?;
    if name.contains(char::is_whitespace) {
        return Err(format!("\"{name}\": a label is one word, no spaces."));
    }
    let kind = arg(v, "type").filter(|t| t != "Address");
    if let Some(k) = &kind
        && !label_sets::LABEL_TYPES.contains(&k.as_str())
    {
        return Err(format!(
            "type {k} is not one of {}.",
            label_sets::LABEL_TYPES.join(", ")
        ));
    }
    Ok(LabelEntry {
        address: label_sets::hex_address(at),
        name,
        comment: arg(v, "comment"),
        kind,
        value_type: arg(v, "value_type"),
        ..Default::default()
    })
}

fn put(cx: &mut App, set: &str, entries: Vec<LabelEntry>) {
    let space = code_space(cx);
    for e in entries {
        // Keep what the set knew about it (its arguments, its children) and change what was given.
        let kept = sets(cx)
            .into_iter()
            .find(|s| s.set_name == set)
            .and_then(|s| {
                s.entries
                    .into_iter()
                    .find(|x| x.address.eq_ignore_ascii_case(&e.address))
            });
        let e = match kept {
            Some(k) => LabelEntry {
                address: k.address.clone(),
                comment: e.comment.or(k.comment.clone()),
                kind: e.kind.or(k.kind.clone()),
                value_type: e.value_type.or(k.value_type.clone()),
                name: e.name,
                ..k
            },
            None => e,
        };
        label_sets::put_entry_in(cx, set, Some(&space), e);
    }
}

fn label_props() -> Value {
    json!({
        "address": string("The address, hex (0x001C8A00)."),
        "name": string("One word: FNC_ for functions as Code Designer names them (FNC_PlayerUpdate), anything for data."),
        "comment": string("What it is, as you worked it out."),
        "type": string("Address (default), Function, Struct, Pointer, Array, String..."),
        "value_type": string("For data: Byte, Half, Word, Float, String..."),
    })
}

/// Labels after @: "@FNC_PlayerUpdate" goes in as its name and address.
fn mentions(cx: &App, query: &str) -> Vec<ai_tools::Mention> {
    let Some(s) = label_sets::sets(cx) else {
        return Vec::new();
    };
    s.sets
        .iter()
        .flat_map(|set| set.entries.iter().map(move |e| (set, e)))
        .filter(|(_, e)| e.parent_address.is_none() && e.name.to_lowercase().contains(query))
        .take(6)
        .map(|(set, e)| ai_tools::Mention {
            label: e.name.clone(),
            detail: format!("label {} ({})", e.address, set.set_name),
            insert: format!("{} ({})", e.name, e.address),
        })
        .collect()
}

pub fn register(cx: &mut App) {
    ai_tools::register_mentions(cx, mentions);
    ai_tools::register(
        cx,
        AiTool::sync(
            "label_sets",
            Risk::Read,
            "The running game's label sets (the Label Manager's): name, how many labels, the space they are for, which is chosen (where labels go) and which are built in (read-only).",
            object(json!({}), &[]),
            |_, cx| {
                let all = sets(cx);
                let active = label_sets::active_set(cx).map(|s| s.set_name.clone());
                if all.is_empty() {
                    return Ok("No label sets for this game yet: label_add makes \"user\".".into());
                }
                let game = label_sets::sets(cx)
                    .map(|s| s.game.clone())
                    .unwrap_or_default();
                let mut out = format!("Label sets for {game}:\n");
                for s in &all {
                    let _ = writeln!(
                        out,
                        "{}{}  {} labels  space {}{}",
                        s.set_name,
                        if active.as_deref() == Some(&s.set_name) {
                            " (chosen)"
                        } else {
                            ""
                        },
                        s.entries.len(),
                        s.space(),
                        if s.locked() {
                            "  built-in, read-only"
                        } else {
                            ""
                        },
                    );
                }
                Ok(out)
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "label_search",
            Risk::Read,
            "Searches the game's label sets: labels whose name, address, comment or type contains the text (case ignored). Without query, lists them (limit applies).",
            object(
                json!({
                    "query": string("Text to look for."),
                    "set": string("Only this set."),
                    "type": string("Only this type (Function, Struct, Pointer...)."),
                    "limit": number("At most this many (default 50)."),
                }),
                &[],
            ),
            |args, cx| {
                let query = arg(args, "query").unwrap_or_default().to_lowercase();
                let only = arg(args, "set");
                let kind = arg(args, "type");
                let limit = count(args, "limit", 50) as usize;
                let mut hits = Vec::new();
                let mut total = 0;
                for s in sets(cx) {
                    if only.as_ref().is_some_and(|o| *o != s.set_name) {
                        continue;
                    }
                    for e in &s.entries {
                        if kind
                            .as_ref()
                            .is_some_and(|k| !e.type_name().eq_ignore_ascii_case(k))
                        {
                            continue;
                        }
                        let text = format!(
                            "{} {} {} {}",
                            e.address,
                            e.name,
                            e.comment.as_deref().unwrap_or_default(),
                            e.type_name()
                        )
                        .to_lowercase();
                        if query.is_empty() || text.contains(&query) {
                            total += 1;
                            if hits.len() < limit {
                                hits.push(line(e, &s.set_name));
                            }
                        }
                    }
                }
                if hits.is_empty() {
                    return Ok("No label matches.".into());
                }
                let more = if total > hits.len() {
                    format!(
                        "\n({} more: narrow the search or raise limit)",
                        total - hits.len()
                    )
                } else {
                    String::new()
                };
                Ok(format!(
                    "{} of {total}:\n{}{more}",
                    hits.len(),
                    hits.join("\n")
                ))
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "label_at",
            Risk::Read,
            "What an address is called: the nearest label at or below it (sets, the game's symbols, modules and the console's own names) as name+offset, and the set entry there with its comment.",
            object(
                json!({
                    "address": string("The address, hex."),
                    "space": string("The memory space (default the console's code space)."),
                }),
                &["address"],
            ),
            |args, cx| {
                let at = address(args, "address")?;
                let space = arg(args, "space").unwrap_or_else(|| code_space(cx));
                label_sets::follow_game(cx);
                let mapped = target::description(cx)
                    .map(|d| labels::label_address(d, &space, at))
                    .unwrap_or(at);
                let mut out = match labels::labels(cx).and_then(|l| l.near(&space, mapped, 0x10000))
                {
                    Some((l, offset)) => format!(
                        "{} is {} ({:?}, from {})",
                        label_sets::hex_address(at),
                        labels::label_text(l, offset),
                        l.label.kind,
                        l.source
                    ),
                    None => format!("{} has no label near it.", label_sets::hex_address(at)),
                };
                if let Some((e, set)) = label_sets::entry_at(cx, &space, mapped) {
                    let _ = write!(out, "\nSet entry: {}", line(&e, &set));
                }
                Ok(out)
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "label_add",
            Risk::Write,
            "Names an address in a label set (the chosen one unless set is given; made when new), or renames it. Disassembly, Memory and the cheats show it at once.",
            {
                let mut props = label_props();
                props["set"] = string("The set (default the chosen one).");
                object(props, &["address", "name"])
            },
            |args, cx| {
                let e = entry(args)?;
                let set = writable(cx, arg(args, "set"))?;
                let text = format!("Labelled {} {} in {set}.", e.address, e.name);
                put(cx, &set, vec![e]);
                Ok(text)
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "label_add_batch",
            Risk::Write,
            "Names many addresses at once (one change to the set). Each label: address, name, and optionally comment, type, value_type.",
            object(
                json!({
                    "labels": array("The labels.", object(label_props(), &["address", "name"])),
                    "set": string("The set (default the chosen one)."),
                }),
                &["labels"],
            ),
            |args, cx| {
                let list = args
                    .get("labels")
                    .and_then(Value::as_array)
                    .ok_or("Pass labels, an array.")?;
                let entries = list
                    .iter()
                    .enumerate()
                    .map(|(i, v)| entry(v).map_err(|e| format!("Label {}: {e}", i + 1)))
                    .collect::<Result<Vec<_>, _>>()?;
                let set = writable(cx, arg(args, "set"))?;
                let n = entries.len();
                put(cx, &set, entries);
                Ok(format!("Labelled {n} addresses in {set}."))
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "label_delete",
            Risk::Write,
            "Removes the label at an address (and the struct members below it) from a set.",
            object(
                json!({
                    "address": string("The address, hex."),
                    "set": string("The set (default the chosen one)."),
                }),
                &["address"],
            ),
            |args, cx| {
                let at = label_sets::hex_address(address(args, "address")?);
                let set = writable(cx, arg(args, "set"))?;
                let had = sets(cx).iter().any(|s| {
                    s.set_name == set
                        && s.entries
                            .iter()
                            .any(|e| e.address.eq_ignore_ascii_case(&at))
                });
                if !had {
                    return Err(format!("{set} has no label at {at}."));
                }
                let key = sets(cx)
                    .into_iter()
                    .find(|s| s.set_name == set)
                    .and_then(|s| {
                        s.entries
                            .into_iter()
                            .find(|e| e.address.eq_ignore_ascii_case(&at))
                    })
                    .map(|e| e.address)
                    .unwrap_or(at.clone());
                label_sets::delete_entry(cx, &set, &key);
                Ok(format!("Removed the label at {at} from {set}."))
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "label_set_choose",
            Risk::Write,
            "Chooses the set labels go in (as the Label Manager's picker does); create: true makes it first when it is new.",
            object(
                json!({
                    "name": string("The set's name."),
                    "create": ai_tools::boolean("Make it when there is none by this name."),
                }),
                &["name"],
            ),
            |args, cx| {
                let name = need(args, "name")?;
                let exists = sets(cx).iter().any(|s| s.set_name == name);
                if !exists {
                    if ai_tools::flag(args, "create") != Some(true) {
                        return Err(format!(
                            "There is no set {name}: pass create: true to make it."
                        ));
                    }
                    let space = code_space(cx);
                    label_sets::create_set_in(cx, &name, Some(&space))?;
                    return Ok(format!("Made {name}; labels go in it now."));
                }
                label_sets::choose_set(cx, &name);
                Ok(format!("Labels go in {name} now."))
            },
        ),
    );
    ai_tools::register(
        cx,
        AiTool::sync(
            "label_struct_member",
            Risk::Write,
            "Names a field of a struct in a label set: a member at a byte offset from a labelled address (label it first with label_add, type Struct or Pointer). Code Designer shows members under their struct and reads their live values.",
            object(
                json!({
                    "parent": string("The struct's address, hex (a label in the set)."),
                    "offset": string("The field's offset from it, hex."),
                    "name": string("The field's name, one word."),
                    "value_type": string("Byte, Half, Word, Float, Pointer, String..."),
                    "comment": string("What it holds."),
                    "set": string("The set (default the chosen one)."),
                }),
                &["parent", "offset", "name"],
            ),
            |args, cx| {
                let parent = label_sets::hex_address(address(args, "parent")?);
                let offset = address(args, "offset")?;
                let name = need(args, "name")?;
                if name.contains(char::is_whitespace) {
                    return Err("A field's name is one word.".into());
                }
                let set = writable(cx, arg(args, "set"))?;
                let parent_key = sets(cx)
                    .into_iter()
                    .find(|s| s.set_name == set)
                    .and_then(|s| s.entries.into_iter().find(|e| e.address.eq_ignore_ascii_case(&parent)))
                    .map(|e| e.address)
                    .ok_or_else(|| format!("{set} has no label at {parent}: label it first (label_add, type Struct)."))?;
                let space = code_space(cx);
                label_sets::put_entry_in(
                    cx,
                    &set,
                    Some(&space),
                    LabelEntry {
                        address: label_sets::child_address(&parent_key, offset),
                        parent_address: Some(parent_key.clone()),
                        offset: Some(offset),
                        name: name.clone(),
                        comment: arg(args, "comment"),
                        value_type: arg(args, "value_type"),
                        ..Default::default()
                    },
                );
                Ok(format!("Named {parent_key}+0x{offset:X} {name} in {set}."))
            },
        ),
    );
}
