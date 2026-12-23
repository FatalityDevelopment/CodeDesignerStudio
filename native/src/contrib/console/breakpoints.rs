//! Breakpoints beyond on and off: their hit count, condition and logging (edited by setting them again, as the debug
//! protocol has no edit), and keeping each game's breakpoints, which the emulator forgets when it closes.

use gpui_kit::{
    App, AsyncApp, Window,
    component::menu::{PopupMenu, PopupMenuItem},
};
use serde_json::{Value, json};

use super::{
    cdp::{self, Cdp, pb},
    target,
};
use crate::{base::storage, workbench::quick_input};

/// The game whose breakpoints the target has.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Kept {
    /// No game yet.
    #[default]
    None,
    /// The game's breakpoints are being set: the target's list is not whole, so it is not saved.
    Setting(String),
    Ready {
        game: String,
        /// Those the target would not take now. They stay saved.
        refused: Vec<pb::Breakpoint>,
    },
}

fn is_execute(b: &pb::Breakpoint) -> bool {
    b.kind == pb::BreakpointKind::Execute as i32
}

fn is_log(b: &pb::Breakpoint) -> bool {
    b.action == pb::BreakpointAction::Log as i32
}

/// What the side bar says beside a breakpoint's address: its label, the CPU when there are several, and its kind
/// unless it is a plain one ("sceCdRead · ee", "ee write").
pub(super) fn about(name: Option<&str>, cpu: Option<&str>, kind: &str) -> String {
    let kind = Some(kind).filter(|k| *k != "execute" && !k.is_empty());
    let place: Vec<&str> = cpu.into_iter().chain(kind).collect();
    let place = place.join(" ");
    [name.unwrap_or_default(), &place]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// What a breakpoint does besides stopping every time: "if a0 == 1 · hit 10 · logs".
pub fn details(b: &pb::Breakpoint) -> String {
    let mut parts = Vec::new();
    if !b.condition.is_empty() {
        parts.push(format!("if {}", b.condition));
    }
    if b.hit_target > 1 {
        parts.push(format!("hit {}", b.hit_target));
    }
    if is_log(b) {
        parts.push(if b.log_format.is_empty() {
            "logs".into()
        } else {
            format!("logs {}", b.log_format)
        });
    }
    parts.join(" · ")
}

/// A logged hit as a line of output. Emulators without messages of their own say only where, so what was accessed
/// is added.
pub fn log_line(logged: &pb::BreakpointLogged) -> String {
    let mut line = format!(
        "[breakpoint {}] {} at {:08x}",
        logged.breakpoint_id, logged.cpu, logged.pc
    );
    if let Some(access) = &logged.access {
        let what = if access.write { "wrote" } else { "read" };
        let at = access.address.as_ref().map(|a| a.address).unwrap_or(0);
        line.push_str(&format!(" {what} {at:08x}"));
        if let Some(value) = access.value.as_ref().and_then(|v| v.u64) {
            line.push_str(&format!(" = 0x{value:x}"));
        }
    }
    if !logged.message.is_empty() {
        line.push_str(&format!(": {}", logged.message));
    }
    line
}

// ── Editing ─────────────────────────────────────────────────────────────────

async fn set(cdp: &Cdp, breakpoint: pb::Breakpoint) -> Result<(), String> {
    let cdp = cdp.clone();
    cdp::run(async move {
        cdp.breakpoints_client()
            .set(pb::SetBreakpointRequest {
                breakpoint: Some(breakpoint),
            })
            .await
    })
    .await?
    .map(|_| ())
    .map_err(|e| cdp::describe(&e))
}

async fn remove(cdp: &Cdp, id: u64) -> Result<(), String> {
    let cdp = cdp.clone();
    cdp::run(async move {
        cdp.breakpoints_client()
            .remove(pb::RemoveBreakpointRequest { id })
            .await
    })
    .await?
    .map(|_| ())
    .map_err(|e| cdp::describe(&e))
}

/// Puts `next` in the place of `old`; `old` comes back when the emulator does not take `next`.
fn replace(old: pb::Breakpoint, next: pb::Breakpoint, cx: &mut App) {
    let Some(cdp) = target::connection(cx) else {
        return;
    };
    cx.spawn(async move |cx: &mut AsyncApp| {
        let mut problem = remove(&cdp, old.id).await.err();
        if problem.is_none()
            && let Err(e) = set(&cdp, next).await
        {
            problem = Some(e);
            if let Err(e) = set(&cdp, old).await {
                problem = Some(format!("{e} (and the breakpoint could not be put back)"));
            }
        }
        cx.update(|cx| {
            if let Some(e) = problem {
                target::log(cx, format!("[error] The breakpoint was not changed: {e}"));
            }
            target::refresh_breakpoints(cx);
        });
    })
    .detach();
}

/// Asks for one of a breakpoint's texts; `change` takes the answer, or says what is wrong with it.
fn ask(
    b: &pb::Breakpoint,
    placeholder: &'static str,
    value: String,
    change: fn(&mut pb::Breakpoint, &str) -> Result<(), String>,
    window: &mut Window,
    cx: &mut App,
) {
    let old = b.clone();
    // The menu gives the focus back when it closes, so the box opens after it.
    window.defer(cx, move |window, cx| {
        quick_input::prompt_with(
            placeholder,
            value,
            move |text, _, cx| {
                let mut next = old.clone();
                match change(&mut next, text.trim()) {
                    Ok(()) if next != old => replace(old.clone(), next, cx),
                    Ok(()) => {}
                    Err(e) => target::log(cx, format!("[warning] {e}")),
                }
            },
            window,
            cx,
        );
    });
}

fn change_hits(b: &mut pb::Breakpoint, text: &str) -> Result<(), String> {
    b.hit_target = match text {
        "" => 0,
        t => t
            .parse()
            .map_err(|_| format!("'{t}' is not a number of hits"))?,
    };
    Ok(())
}

fn change_condition(b: &mut pb::Breakpoint, text: &str) -> Result<(), String> {
    b.condition = text.to_owned();
    Ok(())
}

fn change_message(b: &mut pb::Breakpoint, text: &str) -> Result<(), String> {
    b.log_format = text.to_owned();
    b.action = if text.is_empty() {
        pb::BreakpointAction::Pause
    } else {
        pb::BreakpointAction::Log
    } as i32;
    Ok(())
}

/// What a condition looks like, with registers that CPU has.
fn condition_hint(cpu: &str) -> &'static str {
    match cpu {
        "ee" | "iop" => "Stop only when this is true (a0 == 1, u32[0x100000] > 5); empty: always",
        _ => "Stop only when this is true (r0 == 1, u32[main:0x2000000] > 5); empty: always",
    }
}

/// What a log message looks like.
fn message_hint(cpu: &str) -> &'static str {
    match cpu {
        "ee" | "iop" => {
            "Write this to Output instead of stopping ({a0} shows a value); empty: stop"
        }
        _ => "Write this to Output instead of stopping ({r0} shows a value); empty: stop",
    }
}

/// Adds what can be changed about `b` to a menu: only what this emulator can do.
pub fn edit_items(menu: PopupMenu, b: &pb::Breakpoint, cx: &App) -> PopupMenu {
    let expressions = target::has_capability(cx, "breakpoints.condition");
    let logs = target::has_capability(cx, "breakpoints.log");
    let mut menu = menu;
    if expressions {
        let b = b.clone();
        menu = menu.item(
            PopupMenuItem::new("Edit Condition…").on_click(move |_, window, cx| {
                ask(
                    &b,
                    condition_hint(&b.cpu),
                    b.condition.clone(),
                    change_condition,
                    window,
                    cx,
                )
            }),
        );
    }
    // An emulator without conditions may count a watchpoint's hits without waiting for a number of them.
    if is_execute(b) || expressions {
        let b = b.clone();
        menu = menu.item(
            PopupMenuItem::new("Edit Hit Count…").on_click(move |_, window, cx| {
                let value = match b.hit_target {
                    0 => String::new(),
                    n => n.to_string(),
                };
                ask(
                    &b,
                    "Stop once it was hit this many times; empty: every time",
                    value,
                    change_hits,
                    window,
                    cx,
                )
            }),
        );
    }
    if logs {
        let old = b.clone();
        if expressions {
            menu = menu.item(PopupMenuItem::new("Edit Log Message…").on_click(
                move |_, window, cx| {
                    ask(
                        &old,
                        message_hint(&old.cpu),
                        old.log_format.clone(),
                        change_message,
                        window,
                        cx,
                    )
                },
            ));
        } else {
            menu = menu.item(
                PopupMenuItem::new("Log Instead of Stopping")
                    .checked(is_log(&old))
                    .on_click(move |_, _, cx| {
                        let mut next = old.clone();
                        next.action = if is_log(&old) {
                            pb::BreakpointAction::Pause
                        } else {
                            pb::BreakpointAction::Log
                        } as i32;
                        replace(old.clone(), next, cx);
                    }),
            );
        }
    }
    menu
}

// ── Kept per game ───────────────────────────────────────────────────────────

fn storage_key(game: &str) -> String {
    format!("breakpoints.{game}")
}

fn to_json(b: &pb::Breakpoint) -> Value {
    let at = b.address.clone().unwrap_or_default();
    json!({
        "kind": b.kind,
        "cpu": b.cpu,
        "space": at.space,
        "address": at.address,
        "length": b.length,
        "condition": b.condition,
        "action": b.action,
        "logFormat": b.log_format,
        "enabled": b.enabled,
        "hitTarget": b.hit_target,
        "label": b.label,
    })
}

fn from_json(v: &Value) -> Option<pb::Breakpoint> {
    let text = |key: &str| v[key].as_str().unwrap_or_default().to_owned();
    Some(pb::Breakpoint {
        kind: i32::try_from(v["kind"].as_i64()?).ok()?,
        cpu: text("cpu"),
        address: Some(pb::Address {
            space: text("space"),
            address: v["address"].as_u64()?,
        }),
        length: v["length"].as_u64().unwrap_or(4),
        condition: text("condition"),
        action: i32::try_from(v["action"].as_i64().unwrap_or(1)).unwrap_or(1),
        log_format: text("logFormat"),
        enabled: v["enabled"].as_bool().unwrap_or(true),
        hit_target: v["hitTarget"].as_u64().unwrap_or(0),
        label: text("label"),
        ..Default::default()
    })
}

fn load(game: &str) -> Vec<pb::Breakpoint> {
    storage::get(&storage_key(game))
        .and_then(|v| Some(v.as_array()?.iter().filter_map(from_json).collect()))
        .unwrap_or_default()
}

/// Whether two breakpoints watch the same thing.
fn same_place(a: &pb::Breakpoint, b: &pb::Breakpoint) -> bool {
    (a.kind, &a.cpu, &a.address) == (b.kind, &b.cpu, &b.address)
        && (is_execute(a) || a.length == b.length)
}

/// Saves the game's breakpoints as the target lists them now.
pub fn save(kept: &Kept, listed: &[pb::Breakpoint], expressions: bool) {
    let Kept::Ready { game, refused } = kept else {
        return;
    };
    let refused = refused
        .iter()
        .filter(|r| !listed.iter().any(|b| same_place(b, r)));
    let list: Vec<Value> = listed
        .iter()
        // Another program's condition, in words this emulator does not take back.
        .filter(|b| !b.temporary && (expressions || b.condition.is_empty()))
        .chain(refused)
        .map(to_json)
        .collect();
    let key = storage_key(game);
    if list.is_empty() && storage::get(&key).is_none() {
        return;
    }
    storage::set(&key, Value::Array(list));
}

/// Another game runs than the target's breakpoints are for: those of the last one go, and the ones kept for this
/// one are set. Ones set before the game was known stay, as its own.
pub fn follow_game(cx: &mut App) {
    let game = target::description(cx)
        .and_then(|d| d.game.as_ref())
        .map(|g| g.serial.clone())
        .filter(|s| !s.is_empty());
    let (Some(game), Some(cdp)) = (game, target::connection(cx)) else {
        return;
    };
    let last = match target::kept_breakpoints(cx) {
        Kept::None => None,
        Kept::Setting(g) if g == game => return,
        Kept::Ready { game: g, .. } if g == game => return,
        Kept::Setting(g) | Kept::Ready { game: g, .. } => Some(g),
    };
    target::keep_breakpoints(Kept::Setting(game.clone()), cx);
    let run = target::generation(cx);
    cx.spawn(async move |cx: &mut AsyncApp| {
        let client = cdp.clone();
        let listed = cdp::run(async move {
            client
                .breakpoints_client()
                .list(pb::ListBreakpointsRequest {})
                .await
        })
        .await;
        let mut there = match listed {
            Ok(Ok(reply)) => reply.into_inner().breakpoints,
            // Without the list, what is kept could be set twice: it is left for the next connection.
            _ => return,
        };
        if let Some(last) = last {
            let old = load(&last);
            for b in there.extract_if(.., |b| old.iter().any(|o| same_place(o, b))) {
                let _ = remove(&cdp, b.id).await;
            }
        }
        let mut refused = Vec::new();
        for b in load(&game) {
            if there.iter().any(|t| same_place(t, &b)) {
                continue;
            }
            if cx.update(|cx| target::kept_breakpoints(cx) != Kept::Setting(game.clone())) {
                return;
            }
            if let Err(e) = set(&cdp, b.clone()).await {
                let at = b.address.as_ref().map(|a| a.address).unwrap_or(0);
                cx.update(|cx| {
                    target::log(
                        cx,
                        format!("[warning] The breakpoint kept at {at:08x} was not set: {e}"),
                    )
                });
                refused.push(b);
            }
        }
        cx.update(|cx| {
            // Another game or emulator since then sets its own.
            if target::generation(cx) == run
                && target::kept_breakpoints(cx) == Kept::Setting(game.clone())
            {
                target::keep_breakpoints(Kept::Ready { game, refused }, cx);
                target::refresh_breakpoints(cx);
            }
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_only_what_a_breakpoint_row_does_not_show() {
        assert_eq!(about(None, None, "execute"), "");
        assert_eq!(about(None, Some("ee"), "execute"), "ee");
        assert_eq!(
            about(Some("sceCdRead"), Some("ee"), "execute"),
            "sceCdRead · ee"
        );
        assert_eq!(about(None, Some("ee"), "write"), "ee write");
    }

    fn at(address: u64) -> pb::Breakpoint {
        pb::Breakpoint {
            kind: pb::BreakpointKind::Execute as i32,
            cpu: "ee".into(),
            address: Some(pb::Address {
                space: "ee".into(),
                address,
            }),
            length: 4,
            action: pb::BreakpointAction::Pause as i32,
            enabled: true,
            ..Default::default()
        }
    }

    #[test]
    fn keeps_a_games_breakpoints() {
        let game = "TEST-BREAKPOINTS";
        let mut b = at(0x10_0000);
        b.hit_target = 5;
        b.enabled = false;
        let foreign = pb::Breakpoint {
            condition: "Condition { .. }".into(),
            ..at(0x20)
        };
        let ready = |refused| Kept::Ready {
            game: game.into(),
            refused,
        };
        // Not whole yet: nothing is saved over.
        save(&Kept::Setting(game.into()), std::slice::from_ref(&b), false);
        assert!(load(game).is_empty());
        let listed = [
            pb::Breakpoint {
                id: 7,
                hits: 3,
                ..b.clone()
            },
            foreign,
        ];
        save(&ready(vec![at(0x40)]), &listed, false);
        assert_eq!(load(game), [b.clone(), at(0x40)]);
        // One that was refused and set by hand since is kept once.
        save(&ready(vec![at(0x40)]), &[at(0x40)], false);
        assert_eq!(load(game), [at(0x40)]);
        save(&ready(vec![]), &[], false);
        assert!(load(game).is_empty());
    }

    #[test]
    fn says_what_a_breakpoint_does() {
        let mut b = at(0);
        assert_eq!(details(&b), "");
        change_hits(&mut b, "10").unwrap();
        change_message(&mut b, "hp {a0}").unwrap();
        change_condition(&mut b, "a0 > 1").unwrap();
        assert_eq!(details(&b), "if a0 > 1 · hit 10 · logs hp {a0}");
        assert!(change_hits(&mut b, "ten").is_err());
        change_hits(&mut b, "").unwrap();
        change_message(&mut b, "").unwrap();
        change_condition(&mut b, "").unwrap();
        assert_eq!(b, at(0));
    }
}
