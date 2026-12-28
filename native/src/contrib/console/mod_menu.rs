//! Mod menus, the logic: cheats turned on and off in the game with button combinations, as plain raw codes (no
//! hook). Each cheat has a flag in free memory. Holding the menu's modifier (L1 + R1, say) with the cheat's button
//! sets its flag; adding Select clears it. The cheat's codes run only while its flag is set:
//!
//! ```text
//! E001VVVV 0PPPPPPP    pad == modifier + Up        (E: the next NN lines, here one)
//! 1FFFFFFF 00000001      flag = 1
//! E001WWWW 0PPPPPPP    pad == modifier + Select + Up
//! 1FFFFFFF 00000000      flag = 0
//! E0NN0001 0FFFFFFF    flag == 1
//! ...the cheat's codes
//! ```
//!
//! Never a D here: it guards the rest of its cheat, not one line. A menu cheat may hold one of its own, so each is a
//! block for itself in the engine.

use super::joker::{self, Encoding};

/// The buttons cheats are given, in order: one each.
pub const BUTTONS: [&str; 12] = [
    "up", "down", "left", "right", "triangle", "circle", "cross", "square", "l2", "r2", "l3", "r3",
];
/// The buttons a modifier can use (none of them a cheat's button, nor Select, which turns cheats off).
pub const MODIFIERS: [&str; 3] = ["l1", "r1", "start"];

/// A cheat in the menu: its name and raw code lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub codes: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    pub pad: u32,
    pub enc: Encoding,
    pub modifier: Vec<String>,
    /// Where the flags go: a word each, from here.
    pub flags: u32,
    pub items: Vec<Item>,
}

impl Menu {
    pub fn on_combo(&self, i: usize) -> Vec<String> {
        let mut c = self.modifier.clone();
        c.push(BUTTONS[i].to_owned());
        joker::sort_combo(c.iter().map(String::as_str))
    }

    pub fn off_combo(&self, i: usize) -> Vec<String> {
        let mut c = self.on_combo(i);
        c.push("select".to_owned());
        joker::sort_combo(c.iter().map(String::as_str))
    }

    fn flag(&self, i: usize) -> u32 {
        (self.flags & joker::EE_MASK) + 4 * i as u32
    }
}

/// The menu's codes, a block per cheat, or why it cannot be made.
pub fn codes(menu: &Menu) -> Result<Vec<Vec<String>>, String> {
    if menu.modifier.is_empty() {
        return Err("Choose the modifier: the buttons held to use the menu.".into());
    }
    if menu.items.is_empty() {
        return Err("Tick the cheats to put in the menu.".into());
    }
    if menu.items.len() > BUTTONS.len() {
        return Err(format!("A menu holds {} cheats at most.", BUTTONS.len()));
    }
    if !menu.flags.is_multiple_of(4) {
        return Err("The flags' address must be a multiple of 4.".into());
    }
    let pad = menu.pad & joker::EE_MASK;
    let mut blocks = Vec::new();
    for (i, item) in menu.items.iter().enumerate() {
        if item.codes.is_empty() {
            return Err(format!("\"{}\" has no codes.", item.name));
        }
        let flag = menu.flag(i);
        let on = joker::pad_value(&menu.on_combo(i), menu.enc);
        let off = joker::pad_value(&menu.off_combo(i), menu.enc);
        let mut out = vec![
            format!("E001{on:04X} 0{pad:07X}"),
            format!("1{flag:07X} 00000001"),
            format!("E001{off:04X} 0{pad:07X}"),
            format!("1{flag:07X} 00000000"),
        ];
        for chunk in item.codes.chunks(0xff) {
            out.push(format!("E0{:02X}0001 0{flag:07X}", chunk.len()));
            out.extend(chunk.iter().cloned());
        }
        blocks.push(out);
    }
    Ok(blocks)
}

/// The blocks as text, a blank line between them.
pub fn text(blocks: &[Vec<String>]) -> String {
    let blocks: Vec<String> = blocks.iter().map(|b| b.join("\n")).collect();
    blocks.join("\n\n")
}

/// How to use the menu, a line per cheat.
pub fn guide(menu: &Menu) -> String {
    let modifier = joker::combo_label(&menu.modifier);
    let mut lines = vec![format!(
        "Hold {modifier} and press a cheat's button to turn it on; add Select to turn it off. All start off."
    )];
    for (i, item) in menu.items.iter().enumerate() {
        lines.push(format!(
            "{}: {}",
            joker::combo_label(&menu.on_combo(i)),
            item.name
        ));
    }
    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu(items: Vec<Item>) -> Menu {
        Menu {
            pad: 0x0040_1234,
            enc: Encoding::default(),
            modifier: vec!["l1".into(), "r1".into()],
            flags: 0x000a_0000,
            items,
        }
    }

    #[test]
    fn turns_cheats_on_and_off_with_buttons() {
        let m = menu(vec![
            Item {
                name: "Health".into(),
                codes: vec!["20123450 000003E7".into()],
            },
            Item {
                name: "Ammo".into(),
                codes: vec!["20123460 00000063".into(), "20123464 00000063".into()],
            },
        ]);
        // L1 + R1 + Up pressed: their bits cleared from FFFF (active-low).
        assert_eq!(
            joker::pad_value(&m.on_combo(0), Encoding::default()),
            !(0x0400 | 0x0800 | 0x0010)
        );
        assert_eq!(
            codes(&m).unwrap(),
            vec![
                vec![
                    "E001F3EF 00401234",
                    "100A0000 00000001",
                    "E001F3EE 00401234",
                    "100A0000 00000000",
                    "E0010001 000A0000",
                    "20123450 000003E7",
                ],
                vec![
                    "E001F3BF 00401234",
                    "100A0004 00000001",
                    "E001F3BE 00401234",
                    "100A0004 00000000",
                    "E0020001 000A0004",
                    "20123460 00000063",
                    "20123464 00000063",
                ],
            ]
        );
        let g = guide(&m);
        assert!(g.starts_with("Hold L1 + R1 and press"));
        assert!(g.contains("L1 + R1 + Down: Ammo"));
    }

    #[test]
    fn says_what_is_missing() {
        assert!(
            codes(&menu(Vec::new()))
                .unwrap_err()
                .contains("Tick the cheats")
        );
        let mut m = menu(vec![Item {
            name: "x".into(),
            codes: vec!["20000000 00000001".into()],
        }]);
        m.modifier.clear();
        assert!(codes(&m).unwrap_err().contains("modifier"));
    }
}
