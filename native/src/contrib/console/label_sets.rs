//! Your labels, as Code Designer keeps them (`labelModel.ts`, `labelSets.ts`, `liveLabels.ts`): typed entries in
//! named sets per game, read and written in Code Designer's label-set JSON so sets move between the two tools as
//! they are. A child entry (a struct member, a field behind a pointer) is anchored to its parent: its address is a
//! path, "0x0044D648:+0x0014:+0x0000", resolved at run time by reading the pointer at each step and adding the
//! offset.
//!
//! The native workbench has no console workspace yet, so the game's sets are kept in its state file, as the web
//! build keeps them with none open; Import and Export move them to and from Code Designer's files. Each set's root
//! labels go to the label index (labels.rs) in the user layer, or the OS layer for Code Designer's system sets.

use std::collections::{HashMap, HashSet};

use gpui_kit::{App, Global};
use serde_json::{Map, Value};

use super::{
    cdp::{Cdp, pb},
    labels::{self, Kind, Label, Layer},
    target,
};
use crate::base::storage;

/// Code Designer's label types (LabelType.cs), as its JSON writes them.
pub const LABEL_TYPES: [&str; 10] = [
    "Address",
    "Struct",
    "Function",
    "Array",
    "ArrayOfPointers",
    "LinkedList",
    "String",
    "Pointer",
    "Float",
    "Value",
];
/// Code Designer's value types for a label's data.
pub const VALUE_TYPES: [&str; 12] = [
    "u8", "u16", "u32", "u64", "s8", "s16", "s32", "s64", "float", "double", "pointer", "string",
];

/// The set labels go in when none has been chosen.
pub const DEFAULT_SET: &str = "user";
/// The space labels you add are in, and every set's unless it says otherwise.
pub const EE_SPACE: &str = "ee";
/// IOP RAM, where Code Designer's IOP module sets ("IOP: cdvdman") are.
pub const IOP_SPACE: &str = "iop-ram";

/// One label, as Code Designer's LabelEntry.cs writes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LabelEntry {
    /// Hex address ("0x001C8A00") for a root entry; for a child, its path ("0x0044D648:+0x0014").
    pub address: String,
    pub parent_address: Option<String>,
    pub offset: Option<u64>,
    pub name: String,
    pub comment: Option<String>,
    pub value_type: Option<String>,
    pub hidden: bool,
    /// Its live value is read and shown.
    pub dynamic: bool,
    /// None is Address.
    pub kind: Option<String>,
    pub arg_regs: Vec<String>,
    pub return_regs: Vec<String>,
    pub element_stride: Option<u64>,
    pub element_count: Option<u64>,
    pub node_next_offset: Option<u64>,
    pub node_size: Option<u64>,
}

impl LabelEntry {
    /// The type it has (Address when the file leaves it out).
    pub fn type_name(&self) -> &str {
        self.kind.as_deref().unwrap_or("Address")
    }
}

/// A named collection of labels for one game, as Code Designer's LabelSet.cs writes it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LabelSetData {
    pub set_name: String,
    pub game_id: Option<String>,
    pub is_built_in: bool,
    pub is_system: bool,
    /// The memory space its addresses are in; Studio's addition, left out for the EE's.
    pub space: Option<String>,
    pub entries: Vec<LabelEntry>,
}

impl LabelSetData {
    fn new(name: &str, game: &str) -> Self {
        Self {
            set_name: name.to_owned(),
            game_id: Some(game.to_owned()),
            ..Default::default()
        }
    }

    /// Code Designer's built-in and system sets are read-only.
    pub fn locked(&self) -> bool {
        self.is_built_in || self.is_system
    }

    /// The space its addresses are in: its own, IOP RAM for Code Designer's IOP sets, else the EE's.
    pub fn space(&self) -> &str {
        match &self.space {
            Some(s) if !s.is_empty() => s,
            _ if self.set_name.starts_with("IOP:") => IOP_SPACE,
            _ => EE_SPACE,
        }
    }
}

/// "0x001C8A00", as Code Designer writes addresses.
pub fn hex_address(address: u64) -> String {
    format!("0x{:08X}", address as u32)
}

/// A child's address: its parent's path and its offset ("0x0044D648:+0x0014").
pub fn child_address(parent: &str, offset: u64) -> String {
    format!("{parent}:+0x{offset:04X}")
}

/// A path's root address and the offsets to follow from it; None when it is not one.
pub fn parse_path(path: &str) -> Option<(u64, Vec<u64>)> {
    let mut parts = path.split(':');
    let first = parts.next()?.trim();
    let digits = first
        .strip_prefix("0x")
        .or_else(|| first.strip_prefix("0X"))
        .unwrap_or(first);
    if digits.is_empty() || digits.len() > 8 || !digits.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let root = u64::from_str_radix(digits, 16).ok()?;
    let offsets = parts
        .map(|p| {
            let p = p.trim().trim_start_matches('+');
            let p = p
                .strip_prefix("0x")
                .or_else(|| p.strip_prefix("0X"))
                .unwrap_or(p);
            u64::from_str_radix(p, 16).ok()
        })
        .collect::<Option<Vec<_>>>()?;
    Some((root, offsets))
}

/// A number typed in a form: hex with 0x (or with hex letters), else decimal.
pub fn parse_number(text: &str) -> Option<u64> {
    let t = text.trim();
    if t.is_empty() {
        return None;
    }
    match t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        Some(h) => u64::from_str_radix(h, 16).ok(),
        None if t.chars().any(|c| c.is_ascii_alphabetic()) => u64::from_str_radix(t, 16).ok(),
        None => t.parse().ok(),
    }
}

/// What the listing says about a function from its label: "(a0=playerPtr, a1=flags) → v0=result".
pub fn signature_of(e: &LabelEntry) -> String {
    let args = if e.arg_regs.is_empty() {
        String::new()
    } else {
        format!("({})", e.arg_regs.join(", "))
    };
    let rets = if e.return_regs.is_empty() {
        String::new()
    } else {
        format!("→ {}", e.return_regs.join(", "))
    };
    [args, rets]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The name a label shows in the listing: functions marked as Code Designer marks them (FNC_Name), members by their
/// path of names ("PlayerState.health").
pub fn display_name(e: &LabelEntry, parents: &HashMap<&str, &LabelEntry>) -> String {
    let own = if e.type_name() == "Function" && !e.name.to_lowercase().starts_with("fnc_") {
        format!("FNC_{}", e.name)
    } else {
        e.name.clone()
    };
    let mut chain = Vec::new();
    let mut p = e.parent_address.as_deref().and_then(|a| parents.get(a));
    while let Some(parent) = p {
        if chain.len() >= 16 {
            break;
        }
        chain.insert(0, parent.name.clone());
        p = parent
            .parent_address
            .as_deref()
            .and_then(|a| parents.get(a));
    }
    if chain.is_empty() {
        own
    } else {
        format!("{}.{own}", chain.join("."))
    }
}

// ── Code Designer's JSON ────────────────────────────────────────────────────

fn s(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}
fn n(v: &Value, key: &str) -> Option<u64> {
    v.get(key).and_then(Value::as_u64)
}
fn b(v: &Value, key: &str) -> bool {
    v.get(key).and_then(Value::as_bool).unwrap_or(false)
}
fn strings(v: &Value, key: &str) -> Vec<String> {
    v.get(key)
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default()
}

/// A set from a file's JSON (Code Designer's or Studio's); entries that are not labels are skipped.
pub fn parse_label_set(data: &Value, fallback_name: &str) -> LabelSetData {
    let entries = data
        .get("entries")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|raw| {
                    let address = s(raw, "address")?;
                    let name = s(raw, "name")?;
                    parse_path(&address)?;
                    Some(LabelEntry {
                        address,
                        parent_address: s(raw, "parentAddress"),
                        offset: n(raw, "offset"),
                        name,
                        comment: s(raw, "comment"),
                        value_type: s(raw, "valueType"),
                        hidden: b(raw, "hidden"),
                        dynamic: b(raw, "dynamic"),
                        kind: s(raw, "type")
                            .filter(|t| LABEL_TYPES.contains(&t.as_str()) && t != "Address"),
                        arg_regs: strings(raw, "argRegs"),
                        return_regs: strings(raw, "returnRegs"),
                        element_stride: n(raw, "elementStride"),
                        element_count: n(raw, "elementCount"),
                        node_next_offset: n(raw, "nodeNextOffset"),
                        node_size: n(raw, "nodeSize"),
                    })
                })
                .collect()
        })
        .unwrap_or_default();
    LabelSetData {
        set_name: s(data, "setName").unwrap_or_else(|| fallback_name.to_owned()),
        game_id: s(data, "gameId"),
        is_built_in: b(data, "isBuiltIn"),
        is_system: b(data, "isSystem"),
        space: s(data, "space"),
        entries,
    }
}

/// A JSON value as `JSON.stringify(value, null, 2)` writes it, keys in the order given.
fn pretty(v: &Value, indent: usize, out: &mut String) {
    let pad = "  ".repeat(indent + 1);
    match v {
        Value::Array(a) if !a.is_empty() => {
            out.push_str("[\n");
            for (i, x) in a.iter().enumerate() {
                out.push_str(&pad);
                pretty(x, indent + 1, out);
                out.push_str(if i + 1 < a.len() { ",\n" } else { "\n" });
            }
            out.push_str(&"  ".repeat(indent));
            out.push(']');
        }
        Value::Object(o) if !o.is_empty() => {
            out.push_str("{\n");
            for (i, (k, x)) in o.iter().enumerate() {
                out.push_str(&pad);
                out.push_str(&Value::String(k.clone()).to_string());
                out.push_str(": ");
                pretty(x, indent + 1, out);
                out.push_str(if i + 1 < o.len() { ",\n" } else { "\n" });
            }
            out.push_str(&"  ".repeat(indent));
            out.push('}');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// Ordered fields as an object (serde_json's map keeps keys sorted, so order is kept by writing them ourselves).
struct Ordered(Vec<(&'static str, Value)>);

impl Ordered {
    fn text(&self, indent: usize, out: &mut String) {
        let pad = "  ".repeat(indent + 1);
        out.push_str("{\n");
        for (i, (k, v)) in self.0.iter().enumerate() {
            out.push_str(&format!("{pad}\"{k}\": "));
            pretty(v, indent + 1, out);
            out.push_str(if i + 1 < self.0.len() { ",\n" } else { "\n" });
        }
        out.push_str(&"  ".repeat(indent));
        out.push('}');
    }
}

/// An entry with Code Designer's field order and its defaults left out (an Address type, false flags).
fn entry_fields(e: &LabelEntry) -> Ordered {
    let mut f: Vec<(&'static str, Value)> = vec![("address", e.address.clone().into())];
    let opt_s = |f: &mut Vec<(&'static str, Value)>, k, v: &Option<String>| {
        if let Some(v) = v.as_ref().filter(|v| !v.is_empty()) {
            f.push((k, v.clone().into()));
        }
    };
    opt_s(&mut f, "parentAddress", &e.parent_address);
    if let Some(o) = e.offset {
        f.push(("offset", o.into()));
    }
    f.push(("name", e.name.clone().into()));
    opt_s(&mut f, "comment", &e.comment);
    opt_s(&mut f, "valueType", &e.value_type);
    if e.hidden {
        f.push(("hidden", true.into()));
    }
    if e.dynamic {
        f.push(("dynamic", true.into()));
    }
    if let Some(t) = e.kind.as_ref().filter(|t| t.as_str() != "Address") {
        f.push(("type", t.clone().into()));
    }
    for (k, list) in [("argRegs", &e.arg_regs), ("returnRegs", &e.return_regs)] {
        if !list.is_empty() {
            f.push((k, list.clone().into()));
        }
    }
    for (k, v) in [
        ("elementStride", e.element_stride),
        ("elementCount", e.element_count),
        ("nodeNextOffset", e.node_next_offset),
        ("nodeSize", e.node_size),
    ] {
        if let Some(v) = v {
            f.push((k, v.into()));
        }
    }
    Ordered(f)
}

/// A set as Code Designer writes it: two-space JSON, entries in address order.
pub fn serialize_label_set(set: &LabelSetData) -> String {
    let mut entries: Vec<&LabelEntry> = set.entries.iter().collect();
    entries.sort_by(|a, b| a.address.cmp(&b.address));
    let mut out = String::from("{\n");
    out.push_str(&format!(
        "  \"setName\": {},\n",
        Value::String(set.set_name.clone())
    ));
    if let Some(game) = set.game_id.as_ref().filter(|g| !g.is_empty()) {
        out.push_str(&format!("  \"gameId\": {},\n", Value::String(game.clone())));
    }
    out.push_str(&format!(
        "  \"isBuiltIn\": {},\n  \"isSystem\": {},\n",
        set.is_built_in, set.is_system
    ));
    if let Some(space) = set
        .space
        .as_ref()
        .filter(|s| !s.is_empty() && s.as_str() != EE_SPACE)
    {
        out.push_str(&format!("  \"space\": {},\n", Value::String(space.clone())));
    }
    if entries.is_empty() {
        out.push_str("  \"entries\": []\n}\n");
        return out;
    }
    out.push_str("  \"entries\": [\n");
    for (i, e) in entries.iter().enumerate() {
        out.push_str("    ");
        entry_fields(e).text(2, &mut out);
        out.push_str(if i + 1 < entries.len() { ",\n" } else { "\n" });
    }
    out.push_str("  ]\n}\n");
    out
}

/// A set's root labels as the label index takes them.
pub fn index_labels(set: &LabelSetData) -> Vec<Label> {
    let parents: HashMap<&str, &LabelEntry> = set
        .entries
        .iter()
        .map(|e| (e.address.as_str(), e))
        .collect();
    set.entries
        .iter()
        .filter(|e| !e.hidden && e.parent_address.is_none() && !e.address.contains(':'))
        .filter_map(|e| {
            let (address, _) = parse_path(&e.address)?;
            Some(Label {
                space: set.space().to_owned(),
                address,
                name: display_name(e, &parents),
                kind: match e.type_name() {
                    "Function" => Kind::Function,
                    "Address" => Kind::Label,
                    _ => Kind::Data,
                },
                size: None,
                detail: e.comment.clone().unwrap_or_else(|| set.set_name.clone()),
            })
        })
        .collect()
}

// ── The game's sets ─────────────────────────────────────────────────────────

/// The label sets of the game loaded now, and the one Add Label writes to.
#[derive(Default)]
pub struct LabelSets {
    pub game: String,
    pub sets: Vec<LabelSetData>,
    pub active: String,
    /// Bumped by every change, so views reading live values know to read again.
    pub version: u64,
}

impl Global for LabelSets {}

pub fn sets(cx: &App) -> Option<&LabelSets> {
    cx.try_global::<LabelSets>()
}

/// The set the Label Manager shows and Add Label writes to: the chosen one, else the first.
pub fn active_set(cx: &App) -> Option<&LabelSetData> {
    let s = sets(cx)?;
    s.sets
        .iter()
        .find(|x| x.set_name == s.active)
        .or_else(|| s.sets.first())
}

/// The game labels are kept for: its serial, or "unknown" when the target names none.
fn game_key(cx: &App) -> String {
    target::description(cx)
        .and_then(|d| d.game.as_ref())
        .map(|g| g.serial.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into())
}

fn storage_key(game: &str) -> String {
    format!("labelSets.{game}")
}

fn load(game: &str) -> Vec<LabelSetData> {
    let mut sets: Vec<LabelSetData> = storage::get(&storage_key(game))
        .and_then(|v| v.get("sets").and_then(Value::as_array).cloned())
        .unwrap_or_default()
        .iter()
        .map(|v| parse_label_set(v, DEFAULT_SET))
        .collect();
    sets.sort_by(|a, b| a.set_name.cmp(&b.set_name));
    sets
}

fn save(game: &str, sets: &[LabelSetData]) {
    // Kept as Code Designer's JSON, beside the formats the web build keeps there.
    let mut value = storage::get(&storage_key(game))
        .filter(Value::is_object)
        .unwrap_or_else(|| Value::Object(Map::new()));
    let list: Vec<Value> = sets
        .iter()
        .filter_map(|s| serde_json::from_str(&serialize_label_set(s)).ok())
        .collect();
    value["sets"] = Value::Array(list);
    if value.get("formats").is_none() {
        value["formats"] = Value::Array(Vec::new());
    }
    storage::set(&storage_key(game), value);
}

/// Shows each set's root labels in the label index (and drops sets that are gone).
fn publish(cx: &mut App) {
    let sets: Vec<LabelSetData> = sets(cx).map(|s| s.sets.clone()).unwrap_or_default();
    let names: HashSet<String> = sets.iter().map(|s| format!("set:{}", s.set_name)).collect();
    labels::update(cx, |l| {
        l.retain(|id| !id.starts_with("set:") || names.contains(id));
        for set in &sets {
            let layer = if set.locked() { Layer::Os } else { Layer::User };
            l.set(
                &format!("set:{}", set.set_name),
                layer,
                &set.set_name,
                index_labels(set),
            );
        }
    });
}

/// Loads the sets for the game loaded now, when it is another than last time.
pub fn follow_game(cx: &mut App) {
    let game = game_key(cx);
    if sets(cx).is_some_and(|s| s.game == game) {
        return;
    }
    let loaded = load(&game);
    let active = storage::get_string(&format!("labelSets.active.{game}"))
        .unwrap_or_else(|| DEFAULT_SET.into());
    {
        let s = cx.default_global::<LabelSets>();
        s.game = game;
        s.sets = loaded;
        s.active = active;
        s.version += 1;
    }
    publish(cx);
}

fn mutate(cx: &mut App, f: impl FnOnce(&mut Vec<LabelSetData>, &str)) {
    follow_game(cx);
    let (game, sets) = {
        let s = cx.default_global::<LabelSets>();
        let game = s.game.clone();
        f(&mut s.sets, &game);
        s.sets.sort_by(|a, b| a.set_name.cmp(&b.set_name));
        s.version += 1;
        (game, s.sets.clone())
    };
    save(&game, &sets);
    publish(cx);
}

/// Adds an entry to a set (made when new), or replaces the one at its address.
pub fn put_entry(cx: &mut App, set_name: &str, entry: LabelEntry) {
    put_entry_in(cx, set_name, None, entry);
}

/// As `put_entry`; a set made new is for `space` (None: the EE's).
pub fn put_entry_in(cx: &mut App, set_name: &str, space: Option<&str>, entry: LabelEntry) {
    mutate(cx, |sets, game| {
        if !sets.iter().any(|s| s.set_name == set_name) {
            let mut set = LabelSetData::new(set_name, game);
            set.space = space.filter(|s| *s != EE_SPACE).map(str::to_owned);
            sets.push(set);
        }
        if let Some(set) = sets.iter_mut().find(|s| s.set_name == set_name) {
            set.entries.retain(|e| e.address != entry.address);
            set.entries.push(entry);
        }
    });
}

/// Removes an entry and every member below it.
pub fn delete_entry(cx: &mut App, set_name: &str, address: &str) {
    let below = format!("{address}:");
    mutate(cx, |sets, _| {
        if let Some(set) = sets.iter_mut().find(|s| s.set_name == set_name) {
            set.entries
                .retain(|e| e.address != address && !e.address.starts_with(&below));
        }
    });
}

/// Chooses the set Add Label writes to.
pub fn choose_set(cx: &mut App, set_name: &str) {
    follow_game(cx);
    let s = cx.default_global::<LabelSets>();
    s.active = set_name.to_owned();
    s.version += 1;
    storage::set(&format!("labelSets.active.{}", s.game), set_name);
    cx.refresh_windows();
}

/// Makes a new, empty set for `space` (None: the EE's) and makes it the one labels go in.
pub fn create_set_in(cx: &mut App, set_name: &str, space: Option<&str>) -> Result<(), String> {
    if sets(cx).is_some_and(|s| s.sets.iter().any(|x| x.set_name == set_name)) {
        return Err(format!("There is already a set named {set_name}."));
    }
    let space = space.filter(|s| *s != EE_SPACE).map(str::to_owned);
    mutate(cx, |sets, game| {
        let mut set = LabelSetData::new(set_name, game);
        set.space = space;
        sets.push(set)
    });
    choose_set(cx, set_name);
    Ok(())
}

/// Renames a set.
pub fn rename_set(cx: &mut App, from: &str, to: &str) -> Result<(), String> {
    if sets(cx).is_some_and(|s| s.sets.iter().any(|x| x.set_name == to)) {
        return Err(format!("There is already a set named {to}."));
    }
    mutate(cx, |sets, _| {
        if let Some(set) = sets.iter_mut().find(|s| s.set_name == from) {
            set.set_name = to.to_owned();
        }
    });
    if sets(cx).is_some_and(|s| s.active == from) {
        choose_set(cx, to);
    }
    Ok(())
}

/// Deletes a set.
pub fn delete_set(cx: &mut App, set_name: &str) {
    mutate(cx, |sets, _| sets.retain(|s| s.set_name != set_name));
    if sets(cx).is_some_and(|s| s.active == set_name) {
        choose_set(cx, DEFAULT_SET);
    }
}

/// Adds a set from Code Designer's JSON (an exported set or one from its snapshots folder). Returns its name.
pub fn import_set(cx: &mut App, text: &str, fallback_name: &str) -> Result<String, String> {
    let data: Value =
        serde_json::from_str(text.trim_start_matches('\u{feff}')).map_err(|e| e.to_string())?;
    let set = parse_label_set(&data, fallback_name);
    follow_game(cx);
    let taken: HashSet<String> = sets(cx)
        .map(|s| s.sets.iter().map(|x| x.set_name.clone()).collect())
        .unwrap_or_default();
    let mut name = set.set_name.clone();
    let mut k = 2;
    while taken.contains(&name) {
        name = format!("{} ({k})", set.set_name);
        k += 1;
    }
    let chosen = name.clone();
    mutate(cx, move |sets, game| {
        sets.push(LabelSetData {
            set_name: chosen,
            is_built_in: false,
            game_id: set.game_id.clone().or_else(|| Some(game.to_owned())),
            ..set
        })
    });
    Ok(name)
}

/// The set a label in `space` goes in when the chosen one is not for it: "user" for the EE, "user (arm9)" for others,
/// as a set is for one space.
pub fn default_set(space: &str) -> String {
    match space {
        EE_SPACE => DEFAULT_SET.into(),
        _ => format!("{DEFAULT_SET} ({space})"),
    }
}

/// The set Add Label writes to: the chosen one when it is yours and for `space`, else the space's own.
fn writable_set_name(cx: &App, space: &str) -> String {
    sets(cx)
        .and_then(|s| {
            s.sets
                .iter()
                .find(|x| x.set_name == s.active && !x.locked() && x.space() == space)
        })
        .map(|x| x.set_name.clone())
        .unwrap_or_else(|| default_set(space))
}

/// Your label at an address in the set labels go in, if you gave one.
pub fn user_label_at(cx: &App, space: &str, address: u64) -> Option<LabelEntry> {
    let key = hex_address(address);
    let name = writable_set_name(cx, space);
    sets(cx)?
        .sets
        .iter()
        .find(|s| s.set_name == name && s.space() == space)?
        .entries
        .iter()
        .find(|e| e.parent_address.is_none() && e.address.eq_ignore_ascii_case(&key))
        .cloned()
}

/// Names an address in the set labels go in, or removes your name for it when `name` is empty.
pub fn set_user_label(cx: &mut App, space: &str, address: u64, name: &str) -> Result<(), String> {
    put_user_label(cx, space, address, name, None)
}

/// Names an address and sets its comment (empty: none), as the Address Editor saves them; an empty name removes
/// your label and its comment.
pub fn set_user_label_and_comment(
    cx: &mut App,
    space: &str,
    address: u64,
    name: &str,
    comment: &str,
) -> Result<(), String> {
    let comment = comment.trim();
    if name.trim().is_empty() && !comment.is_empty() {
        return Err("A comment is kept with a label: name the address too.".into());
    }
    put_user_label(
        cx,
        space,
        address,
        name,
        Some((!comment.is_empty()).then(|| comment.to_owned())),
    )
}

fn put_user_label(
    cx: &mut App,
    space: &str,
    address: u64,
    name: &str,
    comment: Option<Option<String>>,
) -> Result<(), String> {
    if space.is_empty() {
        return Err("This processor's memory is not known, so its labels cannot be kept.".into());
    }
    if name.trim().contains(char::is_whitespace) {
        return Err("A label is one word: no spaces.".into());
    }
    follow_game(cx);
    let set = writable_set_name(cx, space);
    let existing = user_label_at(cx, space, address);
    if name.trim().is_empty() {
        if let Some(e) = existing {
            delete_entry(cx, &set, &e.address);
        }
        return Ok(());
    }
    let mut entry = LabelEntry {
        name: name.trim().to_owned(),
        ..existing.unwrap_or_else(|| LabelEntry {
            address: hex_address(address),
            ..Default::default()
        })
    };
    if let Some(comment) = comment {
        entry.comment = comment;
    }
    put_entry_in(cx, &set, Some(space), entry);
    Ok(())
}

/// The set entry at an address of a space (as the label index keys it), and its set.
pub fn entry_at(cx: &App, space: &str, address: u64) -> Option<(LabelEntry, String)> {
    let key = hex_address(address);
    sets(cx)?
        .sets
        .iter()
        .filter(|s| s.space() == space)
        .find_map(|s| {
            s.entries
                .iter()
                .find(|e| e.parent_address.is_none() && e.address.eq_ignore_ascii_case(&key))
                .map(|e| (e.clone(), s.set_name.clone()))
        })
}

// ── Live values ─────────────────────────────────────────────────────────────

/// Reads one ReadMany carries, at most.
const READS_PER_CALL: usize = 4096;

/// Reads `length` bytes at each address of `space` (peeking, so device registers are not disturbed); None for what
/// cannot be read.
pub async fn read_many(
    cdp: &Cdp,
    space: &str,
    addresses: &[u64],
    length: u64,
) -> Result<Vec<Option<Vec<u8>>>, String> {
    let mut out = Vec::with_capacity(addresses.len());
    for chunk in addresses.chunks(READS_PER_CALL) {
        let request = pb::ReadManyRequest {
            ranges: chunk
                .iter()
                .map(|a| pb::AddressRange {
                    space: space.to_owned(),
                    address: *a,
                    length,
                })
                .collect(),
            peek: true,
        };
        let reply = cdp
            .memory_client()
            .read_many(request)
            .await
            .map_err(|s| super::cdp::describe(&s))?;
        out.extend(
            reply
                .into_inner()
                .results
                .into_iter()
                .map(|r| r.unreadable.is_empty().then_some(r.data)),
        );
    }
    Ok(out)
}

fn word(b: &[u8]) -> u64 {
    u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64
}

/// Where each path is now: its root, then for each offset the pointer read there plus the offset. A path whose
/// pointer is null or unreadable has no address. Walked a depth at a time, one read for all of them.
pub async fn resolve_paths(
    cdp: &Cdp,
    space: &str,
    paths: &[String],
) -> Result<HashMap<String, Option<u64>>, String> {
    struct Walk {
        at: Option<u64>,
        offsets: Vec<u64>,
        step: usize,
    }
    let mut state: Vec<(String, Walk)> = paths
        .iter()
        .map(|p| {
            let walk = match parse_path(p) {
                Some((root, offsets)) => Walk {
                    at: Some(root),
                    offsets,
                    step: 0,
                },
                None => Walk {
                    at: None,
                    offsets: Vec::new(),
                    step: 0,
                },
            };
            (p.clone(), walk)
        })
        .collect();
    loop {
        let mut addresses: Vec<u64> = state
            .iter()
            .filter(|(_, w)| w.at.is_some() && w.step < w.offsets.len())
            .filter_map(|(_, w)| w.at)
            .collect();
        if addresses.is_empty() {
            break;
        }
        addresses.sort_unstable();
        addresses.dedup();
        let bytes = read_many(cdp, space, &addresses, 4).await?;
        let pointers: HashMap<u64, u64> = addresses
            .iter()
            .zip(bytes)
            .map(|(a, b)| {
                (
                    *a,
                    b.filter(|b| b.len() >= 4).map(|b| word(&b)).unwrap_or(0),
                )
            })
            .collect();
        for (_, w) in state.iter_mut() {
            if let Some(at) = w.at
                && w.step < w.offsets.len()
            {
                let base = pointers.get(&at).copied().unwrap_or(0);
                w.at = (base != 0).then(|| (base + w.offsets[w.step]) & 0xffff_ffff);
                w.step += 1;
            }
        }
    }
    Ok(state.into_iter().map(|(p, w)| (p, w.at)).collect())
}

/// Bytes a live read of an entry takes (strings read on to their zero).
pub fn live_length(e: &LabelEntry) -> u64 {
    let vt = e.value_type.as_deref().map(str::to_lowercase);
    if e.type_name() == "String" || vt.as_deref() == Some("string") {
        64
    } else if matches!(vt.as_deref(), Some("u64" | "s64" | "double")) {
        8
    } else {
        4
    }
}

/// A zero-terminated string from bytes (latin-1), or None when the first byte is not printable text.
pub fn string_of(bytes: &[u8]) -> Option<String> {
    let printable = |b: u8| (0x20..0x7f).contains(&b);
    if bytes.is_empty() || !printable(bytes[0]) {
        return None;
    }
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    Some(bytes[..end].iter().map(|b| *b as char).collect())
}

fn float_text(v: f64, digits: usize) -> String {
    if v.is_nan() {
        "NaN".into()
    } else if v.is_infinite() {
        if v > 0. { "Inf".into() } else { "-Inf".into() }
    } else {
        // toPrecision: significant digits, trailing zeros kept as JavaScript keeps them.
        let magnitude = if v == 0. {
            0
        } else {
            v.abs().log10().floor() as i32
        };
        if magnitude < -6 || magnitude >= digits as i32 {
            format!("{:.*e}", digits - 1, v)
                .replace("e", "e+")
                .replace("e+-", "e-")
        } else {
            format!("{:.*}", (digits as i32 - 1 - magnitude).max(0) as usize, v)
        }
    }
}

/// A live value as Code Designer shows it: pointers and addresses in hex, floats to 7 digits, values in decimal,
/// the rest by value type (hex when it has none). Strings show their text.
pub fn format_live(bytes: &[u8], e: &LabelEntry) -> String {
    let kind = e.type_name();
    let vt = e.value_type.as_deref().map(str::to_lowercase);
    if kind == "String" || vt.as_deref() == Some("string") {
        return string_of(bytes).unwrap_or_default();
    }
    if bytes.len() < 4 {
        return String::new();
    }
    let u32v = u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    let eight = || (bytes.len() >= 8).then(|| <[u8; 8]>::try_from(&bytes[..8]).unwrap());
    if kind == "Pointer" || (kind == "Address" && vt.is_none()) {
        return hex_address(u32v as u64);
    }
    if kind == "Float" {
        return float_text(f32::from_bits(u32v) as f64, 7);
    }
    if kind == "Value" && vt.is_none() {
        return u32v.to_string();
    }
    match vt.as_deref() {
        Some("u8") => bytes[0].to_string(),
        Some("u16") => u16::from_le_bytes([bytes[0], bytes[1]]).to_string(),
        Some("u32") => u32v.to_string(),
        Some("s8") => (bytes[0] as i8).to_string(),
        Some("s16") => i16::from_le_bytes([bytes[0], bytes[1]]).to_string(),
        Some("s32") => (u32v as i32).to_string(),
        Some("u64") => eight()
            .map(|b| u64::from_le_bytes(b).to_string())
            .unwrap_or_default(),
        Some("s64") => eight()
            .map(|b| i64::from_le_bytes(b).to_string())
            .unwrap_or_default(),
        Some("float") => float_text(f32::from_bits(u32v) as f64, 7),
        Some("double") => eight()
            .map(|b| float_text(f64::from_le_bytes(b), 15))
            .unwrap_or_default(),
        _ => hex_address(u32v as u64),
    }
}

/// The live values of entries at the addresses they are at, as Code Designer reads them: strings up to their zero
/// (or, when the first byte is not text, the string the word there points at), the rest by type. Keyed by entry
/// address.
pub async fn read_live_values(
    cdp: &Cdp,
    space: &str,
    entries: &[(LabelEntry, u64)],
) -> Result<HashMap<String, String>, String> {
    let mut values = HashMap::new();
    let mut by_length: HashMap<u64, Vec<&(LabelEntry, u64)>> = HashMap::new();
    for e in entries {
        by_length.entry(live_length(&e.0)).or_default().push(e);
    }
    let mut pointed: Vec<(&LabelEntry, u64)> = Vec::new();
    for (length, list) in by_length {
        let addresses: Vec<u64> = list.iter().map(|e| e.1).collect();
        let bytes = read_many(cdp, space, &addresses, length).await?;
        for (e, b) in list.iter().zip(bytes) {
            let Some(b) = b else { continue };
            let is_string = e.0.type_name() == "String"
                || e.0
                    .value_type
                    .as_deref()
                    .is_some_and(|v| v.eq_ignore_ascii_case("string"));
            if is_string {
                match string_of(&b) {
                    Some(text) => {
                        values.insert(e.0.address.clone(), format!("\"{text}\""));
                    }
                    None if b.len() >= 4 && word(&b) != 0 => pointed.push((&e.0, word(&b))),
                    None => {}
                }
            } else {
                values.insert(e.0.address.clone(), format_live(&b, &e.0));
            }
        }
    }
    if !pointed.is_empty() {
        let addresses: Vec<u64> = pointed.iter().map(|p| p.1).collect();
        let bytes = read_many(cdp, space, &addresses, 64).await?;
        for (p, b) in pointed.iter().zip(bytes) {
            if let Some(text) = b.as_deref().and_then(string_of) {
                values.insert(p.0.address.clone(), format!("\"{text}\""));
            }
        }
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CODE_DESIGNER_SET: &str = r#"{
  "setName": "socom2-structs",
  "gameId": "SCUS_972.75",
  "isBuiltIn": false,
  "isSystem": false,
  "entries": [
    {
      "address": "0x0044D648",
      "name": "PlayerPtr",
      "type": "Pointer"
    },
    {
      "address": "0x0044D648:+0x0014",
      "parentAddress": "0x0044D648",
      "offset": 20,
      "name": "health",
      "valueType": "float",
      "dynamic": true,
      "type": "Float"
    },
    {
      "address": "0x001C8A00",
      "name": "UpdatePlayer",
      "type": "Function",
      "argRegs": [
        "a0=player"
      ]
    }
  ]
}
"#;

    #[test]
    fn reads_and_writes_code_designers_json_as_it_is() {
        let set = parse_label_set(&serde_json::from_str(CODE_DESIGNER_SET).unwrap(), "x");
        assert_eq!(set.set_name, "socom2-structs");
        assert_eq!(set.entries.len(), 3);
        assert_eq!(set.entries[1].parent_address.as_deref(), Some("0x0044D648"));
        // Written back in Code Designer's order: entries by address, fields as LabelEntry.cs has them.
        let text = serialize_label_set(&set);
        let again = parse_label_set(&serde_json::from_str(&text).unwrap(), "x");
        let mut sorted = set.clone();
        sorted.entries.sort_by(|a, b| a.address.cmp(&b.address));
        assert_eq!(again, sorted);
        assert!(text.find("0x001C8A00").unwrap() < text.find("0x0044D648").unwrap());
        assert!(text.contains("      \"argRegs\": [\n        \"a0=player\"\n      ]"));
    }

    #[test]
    fn names_index_labels_as_code_designer() {
        let set = parse_label_set(&serde_json::from_str(CODE_DESIGNER_SET).unwrap(), "x");
        let labels = index_labels(&set);
        let names: Vec<&str> = labels.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(
            names,
            ["PlayerPtr", "FNC_UpdatePlayer"],
            "members are not roots"
        );
        assert_eq!(signature_of(&set.entries[2]), "(a0=player)");
        let parents: HashMap<&str, &LabelEntry> = set
            .entries
            .iter()
            .map(|e| (e.address.as_str(), e))
            .collect();
        assert_eq!(display_name(&set.entries[1], &parents), "PlayerPtr.health");
    }

    #[test]
    fn parses_paths_numbers_and_live_values() {
        assert_eq!(
            parse_path("0x0044D648:+0x0014:+0x0000"),
            Some((0x44d648, vec![0x14, 0]))
        );
        assert_eq!(parse_path("nope"), None);
        assert_eq!(child_address("0x0044D648", 0x14), "0x0044D648:+0x0014");
        assert_eq!(parse_number("0x10"), Some(16));
        assert_eq!(parse_number("10"), Some(10));
        assert_eq!(parse_number("1f"), Some(31));
        let float = LabelEntry {
            kind: Some("Float".into()),
            ..Default::default()
        };
        assert_eq!(format_live(&1.5f32.to_le_bytes(), &float), "1.500000");
        let pointer = LabelEntry {
            kind: Some("Pointer".into()),
            ..Default::default()
        };
        assert_eq!(
            format_live(&0x0044d648u32.to_le_bytes(), &pointer),
            "0x0044D648"
        );
        let s32 = LabelEntry {
            value_type: Some("s32".into()),
            kind: Some("Value".into()),
            ..Default::default()
        };
        assert_eq!(format_live(&(-5i32).to_le_bytes(), &s32), "-5");
        assert_eq!(string_of(b"hi\0x"), Some("hi".into()));
    }

    #[gpui_kit::test]
    fn each_processors_labels_are_its_own(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            let name = |space: &str, cx: &App| user_label_at(cx, space, 0x100).map(|e| e.name);
            set_user_label(cx, EE_SPACE, 0x100, "main").unwrap();
            set_user_label(cx, "arm9", 0x100, "start").unwrap();
            assert_eq!(name(EE_SPACE, cx).as_deref(), Some("main"));
            assert_eq!(name("arm9", cx).as_deref(), Some("start"));
            assert_eq!(name("arm7", cx), None);
            // A set chosen for one processor takes no labels of another.
            create_set_in(cx, "mine", Some("arm9")).unwrap();
            set_user_label(cx, "arm9", 0x200, "loop").unwrap();
            set_user_label(cx, EE_SPACE, 0x200, "draw").unwrap();
            assert_eq!(entry_at(cx, "arm9", 0x200).unwrap().1, "mine");
            assert_eq!(entry_at(cx, EE_SPACE, 0x200).unwrap().1, DEFAULT_SET);
        });
    }
}
