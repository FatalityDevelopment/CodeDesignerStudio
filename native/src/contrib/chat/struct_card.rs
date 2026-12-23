//! The struct card: a game object's fields with their values, kept current while the game runs.

use gpui_kit::{
    App, InteractiveElement, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, div, px, rgb,
};
use serde_json::Value;

use super::{colour, links, mono_box, muted};
use crate::{
    contrib::console::{
        live_struct::{self, Field, Kind},
        patches,
    },
    platform::{ai_tools::parse_hex, code_colors},
    theme,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub name: String,
    pub address: u64,
    pub space: Option<String>,
    /// The game it is of; in another its values would mean nothing.
    pub game: Option<String>,
    pub fields: Vec<Field>,
}

/// A `struct_show` call: its first line says where and of which game.
pub fn shown(input: &Value, result: &str) -> Option<Object> {
    let head = result.lines().next()?;
    let (name, rest) = head.rsplit_once(" at ")?;
    let (address, rest) = rest.split_once(" in ")?;
    let (space, game) = rest.split_once(" of ")?;
    Some(Object {
        name: name.to_owned(),
        address: parse_hex(address)?,
        space: Some(space.to_owned()),
        game: Some(game.trim().to_owned()).filter(|g| !g.is_empty()),
        fields: live_struct::fields(input).ok()?,
    })
}

/// What `tool_struct_find` found: "  +0024 Float 4 bytes  3 reads, 0 writes  values 1.5  by 00123464".
pub fn found(name: Option<String>, address: u64, result: &str) -> Option<Object> {
    let field = |line: &str| {
        let mut words = line.trim().strip_prefix('+')?.split_whitespace();
        let offset = parse_hex(words.next()?)?;
        let kind = words.next()?;
        let size: u16 = words.next()?.parse().ok()?;
        let kind = match kind {
            "Pointer" => Kind::Pointer,
            other => Kind::parse(other)
                .filter(|k| k.size() == u64::from(size))
                .unwrap_or(Kind::Bytes(size)),
        };
        let used = line.split("bytes").nth(1)?.split(" values").next()?.trim();
        Some(Field {
            offset,
            name: format!("field_{offset:X}"),
            kind,
            comment: used.to_owned(),
        })
    };
    let fields: Vec<Field> = result.lines().filter_map(field).collect();
    (!fields.is_empty()).then(|| Object {
        name: name.unwrap_or_else(|| "Object".into()),
        address,
        space: None,
        game: result
            .lines()
            .find_map(|l| l.strip_prefix("Game: "))
            .map(|g| g.trim().to_owned()),
        fields,
    })
}

fn space(o: &Object, cx: &App) -> Option<String> {
    o.space
        .clone()
        .or_else(|| crate::contrib::console::default_space(cx))
}

/// Whether its values are those of the game now, or why there are none.
pub(super) fn state(o: &Object, cx: &App) -> &'static str {
    match (patches::game(cx), &o.game) {
        (None, _) => "no game running",
        (Some(now), Some(of)) if now != *of => "another game is running",
        _ => "live",
    }
}

pub(super) fn body(id: &str, o: &Object, cx: &App) -> impl IntoElement {
    let palette = code_colors::current();
    let space = space(o, cx).filter(|_| state(o, cx) == "live");
    let now = space.as_deref().and_then(|space| {
        let now = live_struct::watch(space, o.address, live_struct::span(&o.fields), cx)?;
        Some((now, live_struct::big_endian(space, cx)))
    });
    let row = |(i, f): (usize, &Field)| {
        let value = now.as_ref().and_then(|(n, big)| n.value(f, *big));
        let (value, fresh) = value.unwrap_or(("\u{2013}".into(), false));
        let at = o.address + f.offset;
        div()
            .id(SharedString::from(format!("struct-{id}-{i}")))
            .flex()
            .gap(px(10.))
            .whitespace_nowrap()
            .cursor_pointer()
            .hover(|s| s.bg(theme::list_hover()))
            .child(
                div()
                    .flex_none()
                    .w(px(44.))
                    .text_color(colour::address())
                    .child(format!("+{:X}", f.offset)),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(58.))
                    .text_color(palette.mnemonic)
                    .child(f.kind.name()),
            )
            .child(
                div()
                    .flex_none()
                    .w(px(110.))
                    .truncate()
                    .text_color(colour::label())
                    .child(f.name.clone()),
            )
            .child(
                div()
                    .flex_none()
                    .min_w(px(80.))
                    // As the registers: changed ones stand out.
                    .text_color(if fresh { rgb(0xf48771) } else { palette.number })
                    .child(value),
            )
            .child(div().text_color(palette.comment).child(f.comment.clone()))
            .on_click(move |_, window, cx| links::show_memory(at, window, cx))
    };
    div()
        .id(SharedString::from(format!("struct-{id}")))
        .max_h(px(280.))
        .overflow_scroll()
        .text_color(muted())
        .child(
            mono_box()
                .rounded(px(0.))
                .children(o.fields.iter().enumerate().map(row)),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reads_both_tools_answers() {
        let input =
            json!({"name": "Player", "fields": [{"offset": "24", "name": "hp", "type": "u32"}]});
        let o = shown(
            &input,
            "Player at 00345A00 in ee of SLUS-00001\n  +0024 u32 hp = 5\n",
        )
        .unwrap();
        assert_eq!((o.address, o.space.as_deref()), (0x345A00, Some("ee")));
        assert_eq!(o.game.as_deref(), Some("SLUS-00001"));
        assert_eq!(o.fields[0].name, "hp");

        let text = "2 fields from 9 accesses:\n  +0000 Float 4 bytes  3 reads, 0 writes  values 1.5  by 00123464\n  +0010 U128 16 bytes  1 reads, 1 writes  values 0  by 00123464\n\nstruct Object {\n};\nGame: SLUS-00001";
        let o = found(None, 0x1000, text).unwrap();
        assert_eq!(o.fields.len(), 2);
        assert_eq!(
            (o.fields[0].kind, o.fields[1].kind),
            (Kind::Float, Kind::Bytes(16))
        );
        assert_eq!(o.fields[0].comment, "3 reads, 0 writes");
        assert_eq!(o.game.as_deref(), Some("SLUS-00001"));
        assert_eq!(found(None, 0, "Nothing touched 0"), None);
    }
}
