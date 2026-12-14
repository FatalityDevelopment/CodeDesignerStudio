//! The chat's device tools (`web/src/contrib/uiControl/deviceTools.ts`), the same for every console: what is
//! connected to the emulator (its storage slots and the media in them, its expansion slots, the game) and changing
//! that as Console Setup does (insert, eject, create, flush, fit an accessory).

use std::future::Future;

use gpui_kit::App;
use serde_json::Value;

use super::{
    cdp::{self, pb},
    target,
};

pub fn size_text(n: u64) -> String {
    let f = n as f64;
    if n >= 1 << 30 {
        format!("{:.1} GB", f / (1u64 << 30) as f64)
    } else if n >= 1 << 20 {
        format!("{:.1} MB", f / (1u64 << 20) as f64)
    } else if n >= 1024 {
        format!("{:.1} KB", f / 1024.)
    } else {
        format!("{n} bytes")
    }
}

/// Everything connected, as device_list answers it.
pub fn format_devices(d: &pb::TargetDescription) -> String {
    let system = d.system.clone().unwrap_or_default();
    let mut lines = vec![format!(
        "emulator: connected · {}{}",
        system.name,
        if system.variant.is_empty() {
            String::new()
        } else {
            format!(" ({})", system.variant)
        }
    )];
    lines.push(match &d.game {
        Some(g) => format!(
            "game: {}{}{}",
            if g.title.is_empty() {
                "(untitled)"
            } else {
                &g.title
            },
            if g.serial.is_empty() {
                String::new()
            } else {
                format!(" [{}]", g.serial)
            },
            if g.path.is_empty() {
                String::new()
            } else {
                format!(" — {}", g.path)
            }
        ),
        None => "game: none reported".into(),
    });
    lines.push(String::new());
    lines.push("storage slots (device_storage):".into());
    for s in &d.storage {
        let formats: Vec<String> = s
            .formats
            .iter()
            .map(|f| {
                let ext = if f.extensions.is_empty() {
                    " (a folder)".into()
                } else {
                    format!(" ({})", f.extensions.join(", "))
                };
                let sizes = if f.sizes.len() > 1 {
                    format!(
                        " sizes {}",
                        f.sizes
                            .iter()
                            .map(|z| size_text(*z))
                            .collect::<Vec<_>>()
                            .join("/")
                    )
                } else {
                    String::new()
                };
                format!("{}{ext}{sizes}", f.id)
            })
            .collect();
        let now = match &s.current {
            Some(m) => format!(
                "{} · {} · {}{}",
                if m.path.is_empty() {
                    "(no file)"
                } else {
                    &m.path
                },
                m.format,
                size_text(m.size),
                if m.read_only { " · read only" } else { "" }
            ),
            None => "empty".into(),
        };
        lines.push(format!(
            "  {} — {} ({}): {now}",
            s.id,
            s.name,
            if s.hot_swap {
                "swaps while playing"
            } else {
                "swap while stopped"
            }
        ));
        lines.push(format!(
            "    formats: {}{}",
            if formats.is_empty() {
                "none".into()
            } else {
                formats.join("; ")
            },
            if s.provided_by.is_empty() {
                String::new()
            } else {
                format!(" · provided by {}", s.provided_by)
            }
        ));
    }
    if d.storage.is_empty() {
        lines.push("  (none)".into());
    }
    lines.push(String::new());
    lines.push("expansion slots (device_expansion):".into());
    for x in &d.expansions {
        let options: Vec<String> = x
            .options
            .iter()
            .map(|o| {
                format!(
                    "{}{}{}",
                    o.id,
                    if o.id == x.current { " [fitted]" } else { "" },
                    if o.requires_reset {
                        " (needs a reset)"
                    } else {
                        ""
                    }
                )
            })
            .collect();
        lines.push(format!(
            "  {} — {}: {}",
            x.id,
            x.name,
            if options.is_empty() {
                "no options".into()
            } else {
                options.join("; ")
            }
        ));
    }
    if d.expansions.is_empty() {
        lines.push("  (none)".into());
    }
    lines.push(String::new());
    let ports: Vec<&str> = d.input_ports.iter().map(|p| p.name.as_str()).collect();
    lines.push(format!(
        "controller ports: {}",
        if ports.is_empty() {
            "none".into()
        } else {
            ports.join(", ")
        }
    ));
    lines.join("\n")
}

pub fn list(cx: &mut App) -> String {
    match target::description(cx).filter(|_| target::is_connected(cx)).cloned() {
        Some(d) => {
            target::refresh_description(cx);
            format_devices(&d)
        }
        None => "No emulator is connected: start one from Run and Debug to see its memory cards, hard disk and accessories.".into(),
    }
}

fn text(args: &Value, key: &str) -> Option<String> {
    args.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_owned)
}

/// Checks a device_storage / device_expansion call against what is connected, and gives the call to make.
pub fn prepare(
    tool: &str,
    args: &Value,
    cx: &App,
) -> Result<impl Future<Output = Result<Result<String, String>, String>> + use<>, String> {
    let d = target::description(cx)
        .filter(|_| target::is_connected(cx))
        .cloned()
        .ok_or("No emulator is connected: start one from Run and Debug first.")?;
    let cdp = target::connection(cx).ok_or("No emulator is connected.")?;
    let want = text(args, "slot");
    let args = args.clone();
    if tool == "device_expansion" {
        let slot = d
            .expansions
            .iter()
            .find(|x| {
                Some(&x.id) == want.as_ref()
                    || want
                        .as_ref()
                        .is_some_and(|w| x.name.eq_ignore_ascii_case(w))
            })
            .cloned()
            .ok_or_else(|| {
                format!(
                    "No expansion slot {}: device_list names them.",
                    want.unwrap_or_default()
                )
            })?;
        let option = slot
            .options
            .iter()
            .find(|o| Some(&o.id) == text(&args, "option").as_ref())
            .cloned()
            .ok_or_else(|| {
                format!(
                    "{} takes {}.",
                    slot.name,
                    slot.options
                        .iter()
                        .map(|o| o.id.clone())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            })?;
        return Ok(futures::future::Either::Left(cdp::run(async move {
            let request = pb::SetExpansionRequest {
                slot: slot.id.clone(),
                option: option.id.clone(),
                reset: false,
            };
            let reply = cdp
                .expansions_client()
                .set(request)
                .await
                .map_err(|s| cdp::describe(&s))?
                .into_inner();
            Ok(format!(
                "{}: {} fitted.{}",
                slot.name,
                option.name,
                if reply.pending_reset {
                    " It takes effect after a reset."
                } else {
                    ""
                }
            ))
        })));
    }
    let slot = d
        .storage
        .iter()
        .find(|s| {
            Some(&s.id) == want.as_ref()
                || want
                    .as_ref()
                    .is_some_and(|w| s.name.eq_ignore_ascii_case(w))
        })
        .cloned()
        .ok_or_else(|| {
            format!(
                "No storage slot {}: device_list names them ({}).",
                want.unwrap_or_else(|| "(none given)".into()),
                d.storage
                    .iter()
                    .map(|s| s.id.clone())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        })?;
    let action = text(&args, "action").unwrap_or_default();
    let path = text(&args, "path");
    if matches!(action.as_str(), "insert" | "create") && path.is_none() {
        return Err(format!(
            "{action} what? Pass path: a file, or a folder for formats kept as folders."
        ));
    }
    if !matches!(action.as_str(), "insert" | "create" | "eject" | "flush") {
        return Err("action is insert, eject, create or flush.".into());
    }
    Ok(futures::future::Either::Right(cdp::run(async move {
        let c = cdp.storage_client();
        let path = path.unwrap_or_default();
        let fail = |s: tonic::Status| cdp::describe(&s);
        match action.as_str() {
            "insert" => {
                let folder = std::path::Path::new(&path).is_dir();
                let format = if folder {
                    slot.formats
                        .iter()
                        .find(|f| f.extensions.is_empty())
                        .map(|f| f.id.clone())
                        .ok_or(format!("{} takes files, not folders.", slot.name))?
                } else {
                    text(&args, "format").unwrap_or_default()
                };
                let mut c = c;
                c.insert(pb::InsertStorageRequest {
                    slot: slot.id.clone(),
                    path: path.clone(),
                    format,
                    read_only: false,
                })
                .await
                .map_err(fail)?;
            }
            "create" => {
                let format = slot
                    .formats
                    .iter()
                    .find(|f| Some(&f.id) == text(&args, "format").as_ref())
                    .or_else(|| slot.formats.iter().find(|f| !f.extensions.is_empty()))
                    .or(slot.formats.first())
                    .cloned()
                    .unwrap_or_default();
                let size = args
                    .get("size")
                    .and_then(Value::as_u64)
                    .or(format.sizes.first().copied())
                    .unwrap_or(0);
                let insert = args.get("insert").and_then(Value::as_bool).unwrap_or(true);
                let mut c = c;
                c.create(pb::CreateStorageRequest {
                    slot: slot.id.clone(),
                    format: format.id,
                    size,
                    path: path.clone(),
                    insert,
                })
                .await
                .map_err(fail)?;
            }
            "eject" => {
                let mut c = c;
                c.eject(pb::EjectStorageRequest {
                    slot: slot.id.clone(),
                })
                .await
                .map_err(fail)?;
            }
            _ => {
                let mut c = c;
                c.flush(pb::FlushStorageRequest {
                    slot: slot.id.clone(),
                })
                .await
                .map_err(fail)?;
            }
        }
        let done = match action.as_str() {
            "insert" => format!("Inserted {path} in {}.", slot.name),
            "create" => format!("Created {path} for {}.", slot.name),
            "eject" => format!("Ejected {}.", slot.name),
            _ => format!("Saved {} to its file.", slot.name),
        };
        let restart = !slot.hot_swap && action != "flush";
        Ok(format!(
            "{done}{}",
            if restart {
                " This slot is read at boot: restart the game for it to see the change."
            } else {
                ""
            }
        ))
    })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_as_the_web_build() {
        assert_eq!(size_text(8 * 1024 * 1024), "8.0 MB");
        assert_eq!(size_text(512), "512 bytes");
        let d = pb::TargetDescription::default();
        assert!(format_devices(&d).contains("storage slots"));
    }
}
