//! Names for addresses, in layers (`web/src/contrib/console/labels.ts` and `symbols.ts`). Each label set belongs to
//! one layer; where two sets name the same address the higher layer wins (user over game over modules over SDK over
//! OS over hardware), so a name you give always shows. Sets are kept apart by id, so a source replaces its own labels
//! without touching anyone else's.
//!
//! The emulator's symbols (Symbols.List: the game's ELF, the OS's syscall handlers, names other debuggers pushed)
//! are one set per source: the ELF's in the game layer, the OS's ("os:…") in the OS layer, the rest in the user
//! layer. They are read again when the target describes itself, pauses or loads a module.

use std::{
    collections::{BTreeMap, HashMap},
    time::Duration,
};

use gpui_kit::{App, AsyncApp, Global};

use super::{cdp::pb, target};

/// The web build's layers, highest first; modules and SDK labels have no native source yet (hardware labels are the
/// I/O registers, `hardware_map.rs`).
#[allow(dead_code)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Layer {
    User,
    Game,
    Modules,
    Sdk,
    Os,
    Hardware,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Function,
    Data,
    Label,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    /// The memory space it is in (a Describe space id: "ee", "iop-ram"…).
    pub space: String,
    pub address: u64,
    pub name: String,
    pub kind: Kind,
    /// Bytes it covers, when known.
    pub size: Option<u64>,
    /// A line on where it came from.
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Resolved {
    pub label: Label,
    pub layer: Layer,
    pub source: String,
}

struct Set {
    id: String,
    layer: Layer,
    source: String,
    labels: Vec<Label>,
}

/// Every set, and each space's winning label per address.
#[derive(Default)]
pub struct Labels {
    sets: Vec<Set>,
    index: HashMap<String, BTreeMap<u64, Resolved>>,
    symbols_wanted: u64,
}

impl Global for Labels {}

impl Labels {
    fn rebuild(&mut self) {
        let mut index: HashMap<String, BTreeMap<u64, Resolved>> = HashMap::new();
        let mut order: Vec<&Set> = self.sets.iter().collect();
        // Lowest layer first, so higher layers overwrite.
        order.sort_by_key(|s| std::cmp::Reverse(s.layer));
        for set in order {
            for label in &set.labels {
                index.entry(label.space.clone()).or_default().insert(
                    label.address,
                    Resolved {
                        label: label.clone(),
                        layer: set.layer,
                        source: set.source.clone(),
                    },
                );
            }
        }
        self.index = index;
    }

    /// Replaces a set's labels (making the set when it is new).
    pub fn set(&mut self, id: &str, layer: Layer, source: &str, labels: Vec<Label>) {
        match self.sets.iter_mut().find(|s| s.id == id) {
            Some(s) => {
                s.layer = layer;
                s.source = source.to_owned();
                s.labels = labels;
            }
            None => self.sets.push(Set {
                id: id.to_owned(),
                layer,
                source: source.to_owned(),
                labels,
            }),
        }
        self.rebuild();
    }

    /// Drops the sets `keep` refuses.
    pub fn retain(&mut self, keep: impl Fn(&str) -> bool) {
        let before = self.sets.len();
        self.sets.retain(|s| keep(&s.id));
        if self.sets.len() != before {
            self.rebuild();
        }
    }

    /// A space's labels, by address.
    pub fn in_space(&self, space: &str) -> impl Iterator<Item = &Resolved> {
        self.index.get(space).into_iter().flat_map(|m| m.values())
    }

    /// The label at exactly this address.
    pub fn at(&self, space: &str, address: u64) -> Option<&Resolved> {
        self.index.get(space)?.get(&address)
    }

    /// The nearest label at or below an address and the distance to it ("sceCdRead+0x14"): only within `limit`
    /// bytes, or the label's size when it has one.
    pub fn near(&self, space: &str, address: u64, limit: u64) -> Option<(&Resolved, u64)> {
        let (at, label) = self.index.get(space)?.range(..=address).next_back()?;
        let offset = address - at;
        (offset < label.label.size.unwrap_or(limit)).then_some((label, offset))
    }
}

pub fn labels(cx: &App) -> Option<&Labels> {
    cx.try_global::<Labels>()
}

pub fn update<R>(cx: &mut App, f: impl FnOnce(&mut Labels) -> R) -> R {
    let r = f(cx.default_global::<Labels>());
    cx.refresh_windows();
    r
}

/// "name" or "name+0x14".
pub fn label_text(label: &Resolved, offset: u64) -> String {
    if offset == 0 {
        label.label.name.clone()
    } else {
        format!("{}+0x{offset:x}", label.label.name)
    }
}

/// Where labels for a CPU's code addresses are kept: a memory space's addresses wrap at its size (IOP RAM's mirrors,
/// KSEG addresses), so a label at an offset names every alias of it.
pub fn label_address(d: &pb::TargetDescription, space: &str, address: u64) -> u64 {
    match d.spaces.iter().find(|s| s.id == space) {
        Some(s) if s.kind == pb::SpaceKind::Memory as i32 && s.size > 0 => address % s.size,
        _ => address,
    }
}

// ── The emulator's symbols ───────────────────────────────────────────────────

/// The layer a symbol source's names go in.
pub fn layer_of(source: &str) -> Layer {
    if source == "elf" || source.starts_with("elf:") {
        Layer::Game
    } else if source.starts_with("os:") {
        Layer::Os
    } else {
        Layer::User
    }
}

/// Symbols as labels, by source.
pub fn symbol_labels(symbols: &[pb::Symbol]) -> BTreeMap<String, Vec<Label>> {
    let mut by_source: BTreeMap<String, Vec<Label>> = BTreeMap::new();
    for s in symbols {
        let Some(address) = &s.address else { continue };
        let kind = match pb::SymbolKind::try_from(s.kind) {
            Ok(pb::SymbolKind::Function) => Kind::Function,
            Ok(pb::SymbolKind::Data) => Kind::Data,
            _ => Kind::Label,
        };
        by_source.entry(s.source.clone()).or_default().push(Label {
            space: address.space.clone(),
            address: address.address,
            name: s.name.clone(),
            kind,
            size: (s.size > 0).then_some(s.size),
            detail: s.source.clone(),
        });
    }
    by_source
}

fn show_symbols(symbols: &[pb::Symbol], cx: &mut App) {
    let by_source = symbol_labels(symbols);
    update(cx, |l| {
        l.retain(|id| {
            !id.starts_with("symbols:") || by_source.contains_key(&id["symbols:".len()..])
        });
        for (source, labels) in by_source {
            l.set(
                &format!("symbols:{source}"),
                layer_of(&source),
                &source,
                labels,
            );
        }
    });
}

/// Reads the symbols again, once, soon (several changes together read them once).
pub fn refresh_symbols(cx: &mut App) {
    let wanted = update(cx, |l| {
        l.symbols_wanted += 1;
        l.symbols_wanted
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        cx.background_executor()
            .timer(Duration::from_millis(500))
            .await;
        cx.update(|cx| {
            if labels(cx).map(|l| l.symbols_wanted) != Some(wanted) {
                return;
            }
            let symbolic = target::description(cx)
                .is_some_and(|d| d.capabilities.iter().any(|c| c == "symbols"));
            if !target::is_connected(cx) || !symbolic {
                show_symbols(&[], cx);
                return;
            }
            target::call(
                cx,
                "Symbols.List",
                |c| async move {
                    c.symbols_client()
                        .list(pb::ListSymbolsRequest::default())
                        .await
                },
                |reply, cx| show_symbols(&reply.symbols, cx),
            );
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn label(space: &str, address: u64, name: &str, size: Option<u64>) -> Label {
        Label {
            space: space.into(),
            address,
            name: name.into(),
            kind: Kind::Label,
            size,
            detail: String::new(),
        }
    }

    #[test]
    fn higher_layers_win_and_near_finds_the_label_below() {
        let mut l = Labels::default();
        l.set(
            "os",
            Layer::Os,
            "BIOS",
            vec![
                label("ee", 0x100, "osName", None),
                label("ee", 0x200, "sized", Some(8)),
            ],
        );
        l.set(
            "mine",
            Layer::User,
            "Me",
            vec![label("ee", 0x100, "myName", None)],
        );
        assert_eq!(
            l.at("ee", 0x100).map(|r| r.label.name.as_str()),
            Some("myName")
        );
        let (near, offset) = l.near("ee", 0x114, 0x1000).unwrap();
        assert_eq!(label_text(near, offset), "myName+0x14");
        assert!(l.near("ee", 0x208, 0x1000).is_none(), "past a sized label");
        assert!(l.near("ee", 0x80, 0x1000).is_none(), "nothing below");
        l.retain(|id| id != "mine");
        assert_eq!(
            l.at("ee", 0x100).map(|r| r.label.name.as_str()),
            Some("osName")
        );
    }

    #[test]
    fn puts_symbol_sources_in_their_layers() {
        assert_eq!(layer_of("elf:SLUS_200.62"), Layer::Game);
        assert_eq!(layer_of("os:syscalls"), Layer::Os);
        assert_eq!(layer_of("map:game.map"), Layer::User);
    }
}
