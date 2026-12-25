//! The Cheat Scanner's saved addresses: named values kept per game, shown as they are now, written, and frozen (written
//! again and again, whether the Scanner is open or not, until they are let go).

use std::time::Duration;

use gpui_kit::{App, AsyncApp, Global, Task};
use serde_json::{Value, json};

use super::{
    cdp::{self, pb},
    memory_dump,
    scanner::{ScanType, TYPES},
    target,
};
use crate::base::storage;

/// How often a frozen value is written.
const FREEZE: Duration = Duration::from_millis(100);
/// The longest text or pattern kept.
const LONGEST: u64 = 256;

#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub name: String,
    pub space: String,
    pub address: u64,
    pub t: ScanType,
    pub length: u64,
    /// As last read; not kept.
    pub now: Option<Vec<u8>>,
    /// The value it is held at, and the emulator it is held in (`target::generation`); not kept.
    frozen: Option<(u64, Vec<u8>)>,
}

impl Saved {
    pub fn new(space: String, address: u64, t: ScanType, length: u64) -> Self {
        Self {
            name: String::new(),
            space,
            address,
            t,
            length: match t.size() as u64 {
                0 => length.clamp(1, LONGEST),
                size => size,
            },
            now: None,
            frozen: None,
        }
    }

    fn is(&self, space: &str, address: u64) -> bool {
        self.space == space && self.address == address
    }

    fn at(&self) -> pb::Address {
        pb::Address {
            space: self.space.clone(),
            address: self.address,
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "name": self.name,
            "space": self.space,
            "address": self.address,
            "type": self.t.label(),
            "length": self.length,
        })
    }

    fn from_json(v: &Value) -> Option<Self> {
        let label = v["type"].as_str()?;
        let t = TYPES.iter().find(|t| t.1 == label)?.0;
        let length = v["length"].as_u64().unwrap_or(1);
        Some(Self {
            name: v["name"].as_str().unwrap_or_default().to_owned(),
            ..Self::new(
                v["space"].as_str()?.to_owned(),
                v["address"].as_u64()?,
                t,
                length,
            )
        })
    }
}

#[derive(Default)]
pub struct Addresses {
    game: Option<String>,
    pub list: Vec<Saved>,
    freezing: Option<Task<()>>,
    reading: bool,
}

impl Global for Addresses {}

pub fn list(cx: &App) -> &[Saved] {
    cx.try_global::<Addresses>()
        .map(|a| a.list.as_slice())
        .unwrap_or_default()
}

pub fn is_frozen(saved: &Saved, cx: &App) -> bool {
    let run = target::generation(cx);
    saved.frozen.as_ref().is_some_and(|(r, _)| *r == run)
}

fn storage_key(game: &str) -> String {
    format!("scanner.addresses.{game}")
}

/// Shows the addresses kept for the game running now. Nothing stays frozen: another game has other things there.
pub fn follow_game(cx: &mut App) {
    let game = target::description(cx)
        .and_then(|d| d.game.as_ref())
        .map(|g| g.serial.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".into());
    let a = cx.default_global::<Addresses>();
    if a.game.as_ref() == Some(&game) {
        return;
    }
    a.list = storage::get(&storage_key(&game))
        .and_then(|v| Some(v.as_array()?.iter().filter_map(Saved::from_json).collect()))
        .unwrap_or_default();
    a.game = Some(game);
    cx.refresh_windows();
}

fn change(cx: &mut App, f: impl FnOnce(&mut Vec<Saved>)) {
    follow_game(cx);
    let a = cx.default_global::<Addresses>();
    f(&mut a.list);
    if let Some(game) = &a.game {
        let list = a.list.iter().map(Saved::to_json).collect();
        storage::set(&storage_key(game), Value::Array(list));
    }
    cx.refresh_windows();
}

/// The list as text, for another person or another version of the game.
pub fn to_text(cx: &App) -> String {
    let list: Vec<Value> = list(cx).iter().map(Saved::to_json).collect();
    json!({ "savedAddresses": list }).to_string()
}

/// Adds the addresses of such a text; those kept already stay as they are. Answers how many are new.
pub fn add_text(text: &str, cx: &mut App) -> Result<usize, String> {
    let v: Value = serde_json::from_str(text.trim()).unwrap_or_default();
    let new: Vec<Saved> = v["savedAddresses"]
        .as_array()
        .ok_or("The clipboard has no saved addresses: copy a list of them first.")?
        .iter()
        .filter_map(Saved::from_json)
        .collect();
    let mut added = 0;
    change(cx, |list| {
        for s in new {
            if !list.iter().any(|o| o.is(&s.space, s.address)) {
                list.push(s);
                added += 1;
            }
        }
    });
    read(cx);
    Ok(added)
}

/// Keeps an address; one kept already takes the new type.
pub fn add(saved: Saved, cx: &mut App) {
    change(cx, |list| {
        match list.iter_mut().find(|s| s.is(&saved.space, saved.address)) {
            Some(s) => {
                s.t = saved.t;
                s.length = saved.length;
                s.now = None;
                s.frozen = None;
            }
            None => list.push(saved),
        }
    });
    read(cx);
}

pub fn remove(space: &str, address: u64, cx: &mut App) {
    change(cx, |list| list.retain(|s| !s.is(space, address)));
}

pub fn rename(space: &str, address: u64, name: &str, cx: &mut App) {
    change(cx, |list| {
        if let Some(s) = list.iter_mut().find(|s| s.is(space, address)) {
            s.name = name.trim().to_owned();
        }
    });
}

/// Writes a value; a frozen address is held at it from now on.
pub fn write(space: &str, address: u64, bytes: Vec<u8>, cx: &mut App) {
    let run = target::generation(cx);
    let a = cx.default_global::<Addresses>();
    if let Some(s) = a.list.iter_mut().find(|s| s.is(space, address)) {
        // A text written longer or shorter than it was is held as long as it is.
        s.length = (bytes.len() as u64).min(LONGEST);
        if s.frozen.as_ref().is_some_and(|(r, _)| *r == run) {
            s.frozen = Some((run, bytes.clone()));
        }
    }
    let request = pb::WriteMemoryRequest {
        address: Some(pb::Address {
            space: space.to_owned(),
            address,
        }),
        data: bytes,
    };
    memory_dump::write_memory(cx, request, read);
}

/// Holds an address at the value it has now, or lets it go.
pub fn set_frozen(space: &str, address: u64, frozen: bool, cx: &mut App) {
    let run = target::generation(cx);
    let a = cx.default_global::<Addresses>();
    let Some(s) = a.list.iter_mut().find(|s| s.is(space, address)) else {
        return;
    };
    s.frozen = frozen
        .then(|| s.now.clone())
        .flatten()
        .map(|now| (run, now));
    if a.freezing.is_none() {
        let task = cx.spawn(async move |cx: &mut AsyncApp| {
            loop {
                cx.background_executor().timer(FREEZE).await;
                if !freeze_once(cx).await {
                    break;
                }
            }
            cx.update(|cx| cx.default_global::<Addresses>().freezing = None);
        });
        cx.default_global::<Addresses>().freezing = Some(task);
    }
    cx.refresh_windows();
}

/// Writes every frozen value once; false when nothing is frozen any more.
async fn freeze_once(cx: &AsyncApp) -> bool {
    let (writes, cdp) = cx.update(|cx| {
        let writes: Vec<_> = list(cx)
            .iter()
            .filter(|s| is_frozen(s, cx))
            .filter_map(|s| Some((s.at(), s.frozen.clone()?.1)))
            .collect();
        (writes, target::connection(cx))
    });
    let Some(cdp) = cdp.filter(|_| !writes.is_empty()) else {
        return false;
    };
    let result = cdp::run(async move {
        let mut client = cdp.memory_client();
        for (address, data) in writes {
            let request = pb::WriteMemoryRequest {
                address: Some(address.clone()),
                data,
            };
            client.write(request).await.map_err(|e| (address, e))?;
        }
        Ok::<_, (pb::Address, tonic::Status)>(())
    })
    .await;
    // One that cannot be written is let go, not tried ten times a second for ever.
    if let Ok(Err((at, e))) = result {
        cx.update(|cx| {
            let e = cdp::describe(&e);
            target::log(
                cx,
                format!("[error] {:08x} is no longer frozen: {e}", at.address),
            );
            let a = cx.default_global::<Addresses>();
            if let Some(s) = a.list.iter_mut().find(|s| s.is(&at.space, at.address)) {
                s.frozen = None;
            }
            cx.refresh_windows();
        });
    }
    true
}

/// Reads every saved address again.
pub fn read(cx: &mut App) {
    follow_game(cx);
    let Some(cdp) = target::connection(cx) else {
        return;
    };
    let a = cx.default_global::<Addresses>();
    if a.reading || a.list.is_empty() {
        return;
    }
    a.reading = true;
    let ranges: Vec<_> = a
        .list
        .iter()
        .map(|s| pb::AddressRange {
            space: s.space.clone(),
            address: s.address,
            length: s.length,
        })
        .collect();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let read = cdp::run(async move {
            let mut client = cdp.memory_client();
            let mut out = Vec::new();
            for range in ranges {
                let request = pb::ReadMemoryRequest {
                    range: Some(range.clone()),
                    peek: true,
                };
                let bytes = client.read(request).await.ok().map(|r| r.into_inner());
                out.push((
                    range,
                    bytes.filter(|r| r.unreadable.is_empty()).map(|r| r.data),
                ));
            }
            out
        })
        .await
        .unwrap_or_default();
        cx.update(|cx| {
            let a = cx.default_global::<Addresses>();
            a.reading = false;
            let mut changed = false;
            for (range, now) in read {
                if let Some(s) = a
                    .list
                    .iter_mut()
                    .find(|s| s.is(&range.space, range.address) && s.length == range.length)
                {
                    changed |= s.now != now;
                    s.now = now;
                }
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
    fn keeps_addresses_and_their_types(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            add(Saved::new("ee".into(), 0x100, ScanType::U32, 99), cx);
            add(Saved::new("ee".into(), 0x200, ScanType::Text, 5), cx);
            rename("ee", 0x100, " Health ", cx);
            assert_eq!((list(cx)[0].length, list(cx)[1].length), (4, 5));
            // Kept once, as what it was last saved as.
            add(Saved::new("ee".into(), 0x100, ScanType::F32, 4), cx);
            assert_eq!(list(cx).len(), 2);

            let saved = list(cx).to_vec();
            cx.default_global::<Addresses>().game = None;
            cx.default_global::<Addresses>().list.clear();
            follow_game(cx);
            assert_eq!(list(cx), saved);
            assert_eq!(list(cx)[0].name, "Health");
            assert_eq!(list(cx)[0].t, ScanType::F32);

            remove("ee", 0x100, cx);
            remove("ee", 0x200, cx);
            assert!(list(cx).is_empty());
        });
    }

    #[gpui_kit::test]
    fn a_list_is_shared_as_text(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            add(Saved::new("ee".into(), 0x100, ScanType::U32, 4), cx);
            add(Saved::new("ee".into(), 0x200, ScanType::Text, 5), cx);
            rename("ee", 0x100, "Health", cx);
            rename("ee", 0x200, "Name", cx);
            let (text, all) = (to_text(cx), list(cx).to_vec());
            assert_eq!(add_text(&text, cx), Ok(0));

            // The other's own names stay.
            remove("ee", 0x200, cx);
            rename("ee", 0x100, "HP", cx);
            assert_eq!(add_text(&text, cx), Ok(1));
            assert_eq!((list(cx)[0].name.as_str(), &list(cx)[1]), ("HP", &all[1]));
            for other in ["", "something else", "{}", "[1]"] {
                assert!(add_text(other, cx).is_err());
            }
            remove("ee", 0x100, cx);
            remove("ee", 0x200, cx);
        });
    }

    #[gpui_kit::test]
    fn a_frozen_value_is_held_in_its_emulator_only(cx: &mut gpui_kit::TestAppContext) {
        cx.update(|cx| {
            add(Saved::new("ee".into(), 0x300, ScanType::U8, 1), cx);
            // Not read yet: there is no value to hold it at.
            set_frozen("ee", 0x300, true, cx);
            assert!(!is_frozen(&list(cx)[0], cx));
            cx.default_global::<Addresses>().list[0].now = Some(vec![9]);
            set_frozen("ee", 0x300, true, cx);
            assert!(is_frozen(&list(cx)[0], cx));
            write("ee", 0x300, vec![3], cx);
            let run = target::generation(cx);
            assert_eq!(list(cx)[0].frozen, Some((run, vec![3])));
            cx.default_global::<Addresses>().list[0].frozen = Some((run + 1, vec![3]));
            assert!(!is_frozen(&list(cx)[0], cx));
            remove("ee", 0x300, cx);
        });
    }
}
