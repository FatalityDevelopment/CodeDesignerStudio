//! The Mod-Menu Builder: puts the game's cheats on buttons (mod_menu.rs). Tick the cheats, choose the modifier
//! held to use the menu and where its flags go, and the builder writes one cheat of plain raw codes that turns each
//! of them on and off in the game; with a guide to the buttons. Add it to the cheat list, or apply it now.

use gpui_kit::{
    App, AppContext, ClipboardItem, Context, Entity, FocusHandle, Focusable, InteractiveElement,
    IntoElement, ParentElement, Render, StatefulInteractiveElement, Styled, Window,
    component::{
        Sizable,
        input::{Input, InputEvent, InputState},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb, rgba,
};
use serde_json::Value;

use super::{
    cheats::{self, Cheat},
    hook_wizard::{STACK_AREA, free_space, size_text},
    hooks::{self, FreeRun},
    joker::{self, Encoding},
    mod_menu::{self, BUTTONS, Item, MODIFIERS, Menu},
    target,
};
use crate::{
    base::{
        icons::{self},
        storage,
    },
    platform::{commands, contributions::EditorInput, output},
    theme,
    workbench::{
        self,
        page::{self, muted, problem, section_title, tool},
    },
};

pub const MOD_MENU_BUILDER: &str = "console.modMenuBuilder";
const ENGINE_NAME: &str = "Mod Menu";
const STORED_FLAGS: &str = "modMenu.flags";
const STORED_MODIFIER: &str = "modMenu.modifier";
const ERROR: u32 = 0xf48771;
const GOOD: u32 = 0x89d185;

pub fn show(window: &mut Window, cx: &mut App) {
    workbench::editors::open_editor(
        EditorInput {
            type_id: MOD_MENU_BUILDER,
            resource: "console-mod-menu-builder".into(),
            title: "Mod-Menu Builder".into(),
            icon: icons::CHECKLIST,
            description: None,
        },
        true,
        window,
        cx,
    );
}

/// A menu made: its codes, a block per cheat, and how to use it.
type Built = (Vec<Vec<String>>, String);

pub struct ModMenuBuilder {
    focus: FocusHandle,
    pad: Entity<InputState>,
    enc: Encoding,
    flags: Entity<InputState>,
    modifier: Vec<String>,
    /// The ticked cheats, by name.
    picked: Vec<String>,
    runs: Vec<FreeRun>,
    searching: bool,
    busy: bool,
    built: Option<Result<Built, String>>,
    status: Option<(String, bool)>,
}

fn stored_input(
    key: &'static str,
    placeholder: &'static str,
    value: String,
    window: &mut Window,
    cx: &mut Context<ModMenuBuilder>,
) -> Entity<InputState> {
    let state = cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(placeholder);
        s.set_value(value, window, cx);
        s
    });
    cx.subscribe(&state, move |this, s, e: &InputEvent, cx| {
        if matches!(e, InputEvent::Change) {
            if !key.is_empty() {
                storage::set_soon(cx, key, s.read(cx).value().to_string());
            }
            this.built = None;
            cx.notify();
        }
    })
    .detach();
    state
}

impl ModMenuBuilder {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // The pad word as the Controller's Joker panel found it.
        let joker = storage::get("controller.joker").unwrap_or(Value::Null);
        let pad_text = joker["address"].as_str().unwrap_or_default().to_owned();
        let enc = Encoding {
            high: joker["polarity"].as_str() == Some("high"),
            swap: joker["swap"].as_bool().unwrap_or(false),
        };
        let modifier = storage::get_string(STORED_MODIFIER)
            .map(|m| {
                m.split(',')
                    .filter(|b| MODIFIERS.contains(b))
                    .map(str::to_owned)
                    .collect::<Vec<_>>()
            })
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| vec!["l1".into(), "r1".into()]);
        cheats::ensure_loaded(cx);
        let picked = cheats::active(cx)
            .map(|l| {
                l.list
                    .cheats
                    .iter()
                    .filter(|c| c.enabled)
                    .map(|c| c.name.clone())
                    .collect()
            })
            .unwrap_or_default();
        Self {
            focus: cx.focus_handle(),
            pad: stored_input("", "Pad word address", pad_text, window, cx),
            enc,
            flags: stored_input(
                STORED_FLAGS,
                "000F0000",
                storage::get_string(STORED_FLAGS).unwrap_or_default(),
                window,
                cx,
            ),
            modifier,
            picked,
            runs: Vec::new(),
            searching: false,
            busy: false,
            built: None,
            status: None,
        }
    }

    fn cheats(cx: &App) -> Vec<Cheat> {
        cheats::active(cx)
            .map(|l| {
                l.list
                    .cheats
                    .iter()
                    .filter(|c| !c.source.trim().is_empty())
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    fn changed(&mut self, cx: &mut Context<Self>) {
        self.built = None;
        self.status = None;
        cx.notify();
    }

    fn find_free_space(&mut self, cx: &mut Context<Self>) {
        self.searching = true;
        cx.notify();
        let weak = cx.entity().downgrade();
        free_space(cx, move |runs, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.searching = false;
                match runs {
                    Ok(r) => this.runs = r,
                    Err(e) => this.status = Some((e, true)),
                }
                cx.notify();
            });
        });
    }

    /// Compiles each ticked cheat, then writes the menu.
    fn build(&mut self, cx: &mut Context<Self>) {
        let pad = hooks::parse_address(&self.pad.read(cx).value());
        let flags = hooks::parse_address(&self.flags.read(cx).value());
        let (Some(pad), Some(flags)) = (pad, flags) else {
            self.built = Some(Err(
                "Give the pad word's address (find it with the Controller's Joker panel) and where the flags go.".into(),
            ));
            cx.notify();
            return;
        };
        let picked: Vec<Cheat> = Self::cheats(cx)
            .into_iter()
            .filter(|c| self.picked.contains(&c.name))
            .collect();
        self.busy = true;
        self.status = None;
        cx.notify();
        let base = Menu {
            pad,
            enc: self.enc,
            modifier: self.modifier.clone(),
            flags,
            items: Vec::new(),
        };
        type Done = gpui_kit::WeakEntity<ModMenuBuilder>;
        fn step(cx: &mut App, mut rest: std::vec::IntoIter<Cheat>, mut menu: Menu, weak: Done) {
            let Some(cheat) = rest.next() else {
                let built = mod_menu::codes(&menu).map(|c| (c, mod_menu::guide(&menu)));
                let _ = weak.update(cx, |this, cx| {
                    this.busy = false;
                    this.built = Some(built);
                    cx.notify();
                });
                return;
            };
            cheats::compile(cx, cheat.source.clone(), move |r, cx| {
                if r.errors {
                    let line = r.first_error().map(|d| d.line).unwrap_or(1);
                    let _ = weak.update(cx, |this, cx| {
                        this.busy = false;
                        this.built = Some(Err(format!(
                            "\"{}\" did not compile (line {line}).",
                            cheat.name
                        )));
                        cx.notify();
                    });
                    return;
                }
                menu.items.push(Item {
                    name: cheat.name.clone(),
                    codes: r.code_list().iter().map(cheats::code_text).collect(),
                });
                step(cx, rest, menu, weak);
            });
        }
        let weak = cx.entity().downgrade();
        step(cx, picked.into_iter(), base, weak);
    }

    fn built(&self) -> Option<Built> {
        self.built.as_ref()?.as_ref().ok().cloned()
    }

    fn add_to_cheats(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((codes, guide)) = self.built() else {
            return;
        };
        // A cheat for each block, which keeps them apart in the list as well.
        let menu = codes.iter().enumerate().map(|(i, block)| Cheat {
            name: match i {
                0 => "Mod Menu".into(),
                _ => format!("Mod Menu {}", i + 1),
            },
            section: None,
            enabled: false,
            source: block.join("\n"),
            notes: Some(guide.clone()),
        });
        cheats::add_cheats(cx, menu.collect());
        self.status = Some((
            "Added the menu to the cheat list, off: \"Mod Menu\", one for each cheat. Untick the cheats it holds, so they only run from the menu.".into(),
            false,
        ));
        commands::execute("console.cheatManager", window, cx);
        cx.notify();
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
        let Some((codes, _)) = self.built() else {
            return;
        };
        let parse = |l: &String| {
            let (a, v) = l.split_once(' ')?;
            Some(cheats::Code {
                code: u32::from_str_radix(a, 16).ok()?,
                value: u32::from_str_radix(v, 16).ok()?,
            })
        };
        let parsed = codes
            .iter()
            .map(|block| block.iter().filter_map(parse).collect())
            .collect();
        let weak = cx.entity().downgrade();
        cheats::send_to_engine(cx, ENGINE_NAME.into(), parsed, move |r, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.status = Some(match r {
                    Ok(t) => (t, false),
                    Err(e) => (e, true),
                });
                cx.notify();
            });
        });
    }
}

impl Focusable for ModMenuBuilder {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ModMenuBuilder {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = target::is_connected(cx);
        let cheats = Self::cheats(cx);
        let list_name = cheats::active(cx)
            .map(|l| l.list.title.clone())
            .unwrap_or_default();
        // The modifier's buttons.
        let mut modifiers = div().flex().gap(px(6.));
        for (i, b) in MODIFIERS.iter().enumerate() {
            let on = self.modifier.iter().any(|m| m == b);
            modifiers = modifiers.child(
                div()
                    .id(("menu-mod", i))
                    .px(px(10.))
                    .py(px(3.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(if on {
                        theme::focus_border()
                    } else {
                        theme::input_border()
                    })
                    .when(on, |d| {
                        d.bg(theme::button_bg()).text_color(theme::button_fg())
                    })
                    .cursor_pointer()
                    .child(joker::label(b).to_owned())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if on {
                            this.modifier.retain(|m| m != b);
                        } else {
                            this.modifier.push((*b).to_owned());
                        }
                        storage::set(STORED_MODIFIER, this.modifier.join(","));
                        this.changed(cx);
                    })),
            );
        }
        // The cheats, each with the button it gets when ticked.
        let preview = Menu {
            pad: 0,
            enc: self.enc,
            modifier: self.modifier.clone(),
            flags: 0,
            items: Vec::new(),
        };
        let mut list = div()
            .flex()
            .flex_col()
            .rounded(px(2.))
            .border_1()
            .border_color(rgba(0xffffff1a));
        let mut slot = 0;
        for (i, c) in cheats.iter().enumerate() {
            let on = self.picked.contains(&c.name);
            let combo =
                (on && slot < BUTTONS.len()).then(|| joker::combo_label(&preview.on_combo(slot)));
            if on {
                slot += 1;
            }
            let name = c.name.clone();
            list = list.child(
                div()
                    .id(("menu-cheat", i))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(3.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::list_hover()))
                    .child(page::check(on, false))
                    .child(div().flex_1().child(c.name.clone()))
                    .child(
                        div()
                            .font_family("Consolas")
                            .text_size(px(12.))
                            .text_color(if combo.is_none() && on {
                                rgb(ERROR)
                            } else {
                                theme::description_foreground()
                            })
                            .child(match (&combo, on) {
                                (Some(k), _) => k.clone(),
                                (None, true) => "no button left".into(),
                                _ => String::new(),
                            }),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if this.picked.contains(&name) {
                            this.picked.retain(|n| n != &name);
                        } else {
                            this.picked.push(name.clone());
                        }
                        this.changed(cx);
                    })),
            );
        }
        if cheats.is_empty() {
            list = list.child(div().p(px(8.)).child(muted(
                "The game's cheat list is empty: add cheats in the Cheat Manager first.",
            )));
        }
        let mut runs = div().flex().flex_wrap().gap(px(6.));
        for (i, run) in self.runs.iter().copied().enumerate().take(6) {
            runs = runs.child(
                div()
                    .id(("menu-space", i))
                    .px(px(6.))
                    .py(px(1.))
                    .rounded(px(3.))
                    .border_1()
                    .border_color(rgba(0xffffff1a))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::list_hover()))
                    .font_family("Consolas")
                    .text_size(px(12.))
                    .child(format!(
                        "{:08X} {}{}",
                        run.address,
                        size_text(run.length),
                        if run.address >= STACK_AREA {
                            ", near the stack"
                        } else {
                            ""
                        }
                    ))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.flags.update(cx, |s, cx| {
                            s.set_value(format!("{:08X}", run.address), window, cx)
                        });
                    })),
            );
        }
        let built = self.built();
        let has = built.is_some();
        let codes_text = built
            .as_ref()
            .map(|(c, _)| mod_menu::text(c))
            .unwrap_or_default();
        let (high, swap) = (self.enc.high, self.enc.swap);
        div()
            .id("mod-menu-builder")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .p(px(18.))
            .bg(theme::editor_bg())
            .text_size(px(13.))
            .text_color(theme::foreground())
            .child(
                div()
                    .max_w(px(760.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        page::header("Mod-Menu Builder", "Turns the game's cheats on and off from the controller."),
                    )
                    .child(section_title(if list_name.is_empty() { "1. Cheats".to_owned() } else { format!("1. Cheats from \"{list_name}\"") }))
                    .child(list)
                    .child(section_title("2. The modifier: held to use the menu"))
                    .child(modifiers)
                    .child(section_title("3. The pad word"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(10.))
                            .child(div().w(px(110.)).child(Input::new(&self.pad).small()))
                            .child(
                                div()
                                    .id("menu-high")
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .cursor_pointer()
                                    .child(page::check(high, false))
                                    .child("Pressed reads 1")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.enc.high = !high;
                                        this.changed(cx);
                                    })),
                            )
                            .child(
                                div()
                                    .id("menu-swap")
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .cursor_pointer()
                                    .child(page::check(swap, false))
                                    .child("Bytes swapped")
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.enc.swap = !swap;
                                        this.changed(cx);
                                    })),
                            )
                            .child(tool("menu-controller", icons::GAME, Some("Find It".into()), true, false).on_click(|_, window, cx| {
                                commands::execute("console.controller", window, cx)
                            })),
                    )
                    .child(muted("Where the game keeps the buttons held: the Controller's Joker panel finds it, and the builder starts from what it found."))
                    .child(section_title("4. Where the flags go"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().w(px(110.)).child(Input::new(&self.flags).small()))
                            .child(
                                tool("menu-find", icons::SEARCH, Some("Find Free Space".into()), connected && !self.searching, false)
                                    .tooltip(|w, cx| Tooltip::new("Look for runs of zeros in EE RAM").build(w, cx))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if connected && !this.searching {
                                            this.find_free_space(cx)
                                        }
                                    })),
                            )
                            .child(muted("A word per cheat.")),
                    )
                    .when(self.searching, |d| d.child(muted("Reading EE RAM…")))
                    .child(runs)
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(6.))
                            .child(
                                tool("menu-build", icons::WAND, Some((if self.busy { "Building…" } else { "Build Menu" }).into()), !self.busy && !self.picked.is_empty(), true)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if !this.busy {
                                            this.build(cx)
                                        }
                                    })),
                            )
                            .child(div().flex_1())
                            .child(tool("menu-copy", icons::COPY, Some("Copy Codes".into()), has, false).on_click(move |_, _, cx| {
                                if !codes_text.is_empty() {
                                    cx.write_to_clipboard(ClipboardItem::new_string(codes_text.clone()));
                                    output::log(cx, "Copied the mod menu's codes.");
                                }
                            }))
                            .child(tool("menu-add", icons::ADD, Some("Add to Cheats".into()), has, false).on_click(cx.listener(move |this, _, window, cx| {
                                if has {
                                    this.add_to_cheats(window, cx)
                                }
                            })))
                            .child(tool("menu-apply", icons::PLAY, Some("Apply Now".into()), has && connected, false).on_click(cx.listener(move |this, _, _, cx| {
                                if has && connected {
                                    this.apply(cx)
                                }
                            }))),
                    )
                    .when_some(self.status.clone(), |d, (t, bad)| d.child(muted(t).text_color(rgb(if bad { ERROR } else { GOOD }))))
                    .when_some(self.built.clone(), |d, built| match built {
                        Err(e) => d.child(problem(e)),
                        Ok((codes, guide)) => d
                            .child(section_title("The buttons"))
                            .child(div().flex().flex_col().gap(px(2.)).children(guide.lines().map(|l| div().child(l.to_owned())).collect::<Vec<_>>()))
                            .child(section_title(format!("The codes ({})", codes.iter().map(Vec::len).sum::<usize>())))
                            .child(
                                div()
                                    .p(px(8.))
                                    .rounded(px(2.))
                                    .bg(rgb(0x181818))
                                    .font_family("Consolas")
                                    .text_size(px(12.))
                                    .flex()
                                    .flex_col()
                                    .gap(px(8.))
                                    .children(codes.iter().map(|block| {
                                        div().children(block.iter().map(|l| div().child(l.clone())).collect::<Vec<_>>())
                                    }).collect::<Vec<_>>()),
                            ),
                    }),
            )
    }
}
