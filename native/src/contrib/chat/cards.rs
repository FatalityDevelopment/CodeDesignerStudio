//! What Studio's tools did, as cards under their calls: a listing with its way to the Disassembly, memory, a cheat
//! with Apply and Stop, and the labels Claude gave. A card shows the call's own input and result; its buttons do what
//! the user could do in the panel it is about.

use gpui_kit::{App, SharedString, Window};
use serde_json::{Value, json};

use super::{code, look};
use crate::platform::{ai_tools, commands, notifications};

/// A label Claude gave.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub address: String,
    pub name: String,
    pub comment: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Card {
    /// Code: a listing, or a script that writes it back.
    Code {
        address: Option<u64>,
        text: String,
        script: bool,
    },
    Memory {
        address: Option<u64>,
        text: String,
    },
    /// A cheat: `source` when the call gave it, else one of a list by its name.
    Cheat {
        name: String,
        place: String,
        notes: String,
        source: Option<String>,
        /// What Apply and Stop call it in the emulator's cheat engine.
        engine: String,
        list: Option<String>,
        /// What the tool answered.
        said: String,
    },
    Labels {
        labels: Vec<Label>,
        said: String,
    },
    /// What a function calls.
    Graph {
        root: super::graph_card::Node,
        cpu: Option<String>,
        text: String,
    },
    /// A game object's fields.
    Struct(super::struct_card::Object),
}

/// A Studio tool's own name (`mcp__studio__cheat_add` → cheat_add).
fn studio_tool(name: &str) -> Option<&str> {
    look::mcp_parts(name)
        .filter(|(server, _)| *server == "studio")
        .map(|(_, tool)| tool)
}

/// A listing without the padding that lines its comments up: the chat is narrow.
fn tight(listing: &str) -> String {
    let lines = listing.lines().map(|l| match l.split_once(" ;") {
        Some((code, comment)) => format!("{}  ;{comment}", code.trim_end()),
        None => l.trim_end().to_owned(),
    });
    lines.collect::<Vec<_>>().join("\n")
}

/// Whether a call's card stays in the chat when its neighbours fold to a line: what changed the game or its lists, and what
/// is there to go on using.
pub fn keeps(name: &str) -> bool {
    matches!(
        studio_tool(name),
        Some(
            "cheat_add"
                | "cheat_edit"
                | "cheat_apply"
                | "label_add"
                | "label_add_batch"
                | "code_callgraph"
                | "struct_show"
                | "tool_struct_find"
        )
    )
}

/// The card of a finished call that went well.
pub fn card(name: &str, input: &Value, result: &str) -> Option<Card> {
    let s = |k: &str| ai_tools::arg(input, k);
    let said = || result.trim().to_owned();
    let labels = |list: Vec<&Value>| {
        let labels: Vec<Label> = list
            .into_iter()
            .filter_map(|v| {
                Some(Label {
                    address: ai_tools::arg(v, "address")?,
                    name: ai_tools::arg(v, "name")?,
                    comment: ai_tools::arg(v, "comment").unwrap_or_default(),
                })
            })
            .collect();
        (!labels.is_empty()).then(|| Card::Labels {
            labels,
            said: said(),
        })
    };
    let address = || {
        s("address")
            .as_deref()
            .and_then(ai_tools::parse_hex)
            .or_else(|| code::first_address(result))
    };
    match studio_tool(name) {
        Some("code_to_cds") => Some(Card::Code {
            address: address(),
            text: result.to_owned(),
            script: true,
        }),
        Some(tool @ ("cheat_add" | "cheat_edit" | "cheat_compile" | "cheat_apply")) => {
            let source = s("source");
            // An edit that leaves the code as it was has nothing to show but its line.
            if source.is_none() && tool != "cheat_apply" {
                return None;
            }
            let name = s("new_name")
                .or_else(|| s("name"))
                .unwrap_or_else(|| "Claude".into());
            Some(Card::Cheat {
                place: [s("list"), s("section")]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" › "),
                notes: s("notes").unwrap_or_default(),
                engine: s("engine_name").unwrap_or_else(|| name.clone()),
                name: if tool == "cheat_compile" && s("name").is_none() {
                    "Compiled".into()
                } else {
                    name
                },
                source,
                list: s("list"),
                said: said(),
            })
        }
        Some("label_add") => labels(vec![input]),
        Some("label_add_batch") => labels(input.get("labels")?.as_array()?.iter().collect()),
        Some("code_callgraph") => {
            let depth = ai_tools::count(input, "depth", 2).clamp(1, 4) as usize;
            Some(Card::Graph {
                root: super::graph_card::parse(result, depth)?,
                cpu: s("cpu"),
                text: said(),
            })
        }
        Some("struct_show") => super::struct_card::shown(input, result).map(Card::Struct),
        Some("tool_struct_find") => {
            super::struct_card::found(s("name"), address()?, result).map(Card::Struct)
        }
        Some("code_listing") => Some(Card::Code {
            address: address(),
            text: tight(result),
            script: false,
        }),
        // Another server's tools (an emulator's own) by what they answered.
        _ => {
            look::mcp_parts(name)?;
            if code::is_listing(result) {
                Some(Card::Code {
                    address: code::first_address(result),
                    text: tight(result),
                    script: false,
                })
            } else if code::is_hex_dump(result) {
                Some(Card::Memory {
                    address: code::first_address(result),
                    text: result.to_owned(),
                })
            } else {
                None
            }
        }
    }
}

/// Runs one of Studio's tools for the user, who pressed a button, and says how it went.
fn run(tool: &str, args: Value, cx: &mut App) {
    let Some(tool) = ai_tools::find(cx, tool) else {
        return;
    };
    (tool.run)(
        args,
        cx,
        Box::new(|result, cx| match result {
            Ok(text) => notifications::info(cx, text.text),
            Err(text) => notifications::info(cx, format!("Not applied: {text}")),
        }),
    );
}

/// Applies a cheat every frame, as cheat_apply does, until Stop.
pub fn apply(engine: &str, source: Option<&str>, name: &str, list: Option<&str>, cx: &mut App) {
    let mut args = json!({ "engine_name": engine });
    match source {
        Some(source) => args["source"] = source.into(),
        None => {
            args["name"] = name.into();
            if let Some(list) = list {
                args["list"] = list.into();
            }
        }
    }
    run("cheat_apply", args, cx);
}

pub fn stop(engine: &str, cx: &mut App) {
    run("cheat_stop", json!({ "engine_name": engine }), cx);
}

/// Opens code in a new untitled editor.
pub fn open_text(text: String, window: &mut Window, cx: &mut App) {
    commands::execute_with(
        "workbench.action.files.newUntitledFile",
        Some(SharedString::from(text)),
        window,
        cx,
    );
}

pub fn copy(text: &str, cx: &mut App) {
    cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(text.to_owned()));
}

/// What a code block of a reply offers beside Copy.
#[derive(Debug, Default, PartialEq)]
pub struct Offers {
    /// A script or codes: Open as Script and Apply.
    pub script: bool,
    /// The address its code is at, for the Disassembly.
    pub address: Option<u64>,
}

pub fn offers(lang: &str, text: &str) -> Offers {
    let lang = lang.to_ascii_lowercase();
    let assembly = crate::contrib::console::fence_tokens(&lang, "").is_some();
    if !assembly
        && !matches!(
            lang.as_str(),
            "" | "codes" | "pnach" | "listing" | "disassembly"
        )
    {
        return Offers::default();
    }
    // `address $00100000` in a script; the first line's address in a listing.
    let written = text.lines().find_map(|l| {
        let l = l.trim();
        let rest = l
            .get(..8)
            .filter(|w| w.eq_ignore_ascii_case("address "))
            .map(|_| &l[8..])?;
        ai_tools::parse_hex(rest.split_whitespace().next()?)
    });
    let codes = text.lines().any(crate::contrib::console::is_raw_line);
    let script = match lang.as_str() {
        "cds" | "codedesigner" | "code-designer" => true,
        "codes" => codes,
        // Assembly without an address goes nowhere; with one it is a script.
        _ => written.is_some(),
    };
    Offers {
        script,
        address: written.or_else(|| {
            code::is_listing(text)
                .then(|| code::first_address(text))
                .flatten()
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_cards_of_what_studios_tools_did() {
        let listing = "  00100000  lui a0, $0010\n  00100004  jr ra\n";
        let c = card(
            "mcp__studio__code_listing",
            &json!({"address": "0x00100000"}),
            listing,
        );
        assert!(
            matches!(
                c,
                Some(Card::Code {
                    address: Some(0x10_0000),
                    script: false,
                    ..
                })
            ),
            "{c:?}"
        );
        assert_eq!(tight("  jal f          ; name ; x"), "  jal f  ; name ; x");
        // An emulator's own tools, by what they answer.
        assert!(matches!(
            card("mcp__ps2__disassemble", &json!({}), listing),
            Some(Card::Code { .. })
        ));
        assert!(matches!(
            card(
                "mcp__ps2__read_memory",
                &json!({}),
                "00100000  27 BD FF F0 00 00 00 00"
            ),
            Some(Card::Memory {
                address: Some(0x10_0000),
                ..
            })
        ));
        assert_eq!(card("Bash", &json!({}), listing), None);
        assert_eq!(card("mcp__studio__studio_status", &json!({}), "x"), None);

        let c = card(
            "mcp__studio__cheat_add",
            &json!({"name": "Moon Jump", "source": "address $00100000\nnop", "section": "Moves"}),
            "Added Moon Jump in Codes (1 code).",
        );
        match c {
            Some(Card::Cheat {
                name,
                place,
                engine,
                source,
                ..
            }) => {
                assert_eq!((name.as_str(), engine.as_str()), ("Moon Jump", "Moon Jump"));
                assert_eq!(place, "Moves");
                assert!(source.is_some());
            }
            other => panic!("{other:?}"),
        }
        // Only its notes changed.
        assert_eq!(
            card("mcp__studio__cheat_edit", &json!({"name": "a"}), "Changed"),
            None
        );
        let c = card(
            "mcp__studio__label_add_batch",
            &json!({"labels": [{"address": "00100000", "name": "A"}, {"name": "no address"}]}),
            "Labelled",
        );
        assert!(matches!(c, Some(Card::Labels { labels, .. }) if labels.len() == 1));
        assert!(keeps("mcp__studio__cheat_apply") && !keeps("mcp__studio__code_listing"));
        assert!(!keeps("mcp__other__cheat_apply"));
    }

    #[test]
    fn offers_what_a_code_block_can_do() {
        let o = offers("cds", "address $00123450\nnop");
        assert_eq!((o.script, o.address), (true, Some(0x12_3450)));
        let o = offers("mips", "lw v0, 0(a0)");
        assert_eq!((o.script, o.address), (false, None));
        let o = offers("mips", "  00100000  lw v0, 0(a0)");
        assert_eq!((o.script, o.address), (false, Some(0x10_0000)));
        assert!(offers("codes", "20123456 000003E8").script);
        assert_eq!(offers("rust", "address 1"), Offers::default());
    }
}
