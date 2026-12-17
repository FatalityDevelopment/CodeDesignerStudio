//! Function Signatures: names a game's functions from another game's. Make a set from a game whose functions are
//! named (its ELF's symbols, or your labels): each function becomes a signature (signatures.rs), saved in Studio's
//! `signatures` folder. In another game, search for a set: each signature found in exactly one place names a
//! function there, and Add Labels gives those places the names (where you have not named them yourself).

use gpui_kit::{
    App, AppContext, Context, Entity, FocusHandle, Focusable, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    component::{
        Sizable,
        input::{Input, InputState},
        tooltip::Tooltip,
    },
    div,
    prelude::FluentBuilder,
    px, rgb, rgba,
};
use std::path::PathBuf;

use super::{
    cheats,
    hook_wizard::{heading, note, read_ee_ram, tool},
    hooks, label_sets,
    labels::{self, Kind},
    signatures::{self, Match, SignatureSet},
    target,
};
use crate::{base::icons, platform::contributions::EditorInput, theme, workbench};

pub const SIGNATURES: &str = "console.functionSignatures";
const ERROR: u32 = 0xf48771;
const GOOD: u32 = 0x89d185;

pub fn show(window: &mut Window, cx: &mut App) {
    workbench::editors::open_editor(
        EditorInput {
            type_id: SIGNATURES,
            resource: "console-function-signatures".into(),
            title: "Function Signatures".into(),
            icon: icons::SYMBOL_NAMESPACE,
            description: None,
        },
        true,
        window,
        cx,
    );
}

/// Studio's signature sets: `signatures/` in its own folder, shared by every game.
pub fn folder() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default())
        .join("CodeDesignerStudio")
        .join("signatures")
}

pub(super) fn read_sets() -> Vec<(PathBuf, Result<SignatureSet, String>)> {
    let Ok(entries) = std::fs::read_dir(folder()) else {
        return Vec::new();
    };
    let mut sets: Vec<(PathBuf, Result<SignatureSet, String>)> = entries
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("json"))
        })
        .map(|p| {
            let set = std::fs::read_to_string(&p)
                .map_err(|e| e.to_string())
                .and_then(|t| signatures::parse(&t));
            (p, set)
        })
        .collect();
    sets.sort_by(|a, b| a.0.cmp(&b.0));
    sets
}

pub struct SignatureView {
    focus: FocusHandle,
    name: Entity<InputState>,
    sets: Vec<(PathBuf, Result<SignatureSet, String>)>,
    chosen: Option<PathBuf>,
    busy: bool,
    message: Option<(String, bool)>,
    matches: Vec<Match>,
}

impl SignatureView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("Set name, such as libc"));
        let sets = read_sets();
        Self {
            focus: cx.focus_handle(),
            name,
            chosen: sets.first().map(|s| s.0.clone()),
            sets,
            busy: false,
            message: None,
            matches: Vec::new(),
        }
    }

    fn say(&mut self, text: impl Into<String>, error: bool, cx: &mut Context<Self>) {
        self.busy = false;
        self.message = Some((text.into(), error));
        cx.notify();
    }

    /// The named functions of the game, from its labels: address and size when known.
    fn functions(cx: &App) -> Vec<(String, u32, Option<u32>)> {
        let Some(l) = labels::labels(cx) else {
            return Vec::new();
        };
        l.in_space("ee")
            .filter(|r| r.label.kind == Kind::Function)
            .filter(|r| !r.label.name.starts_with("FUN_") && !r.label.name.starts_with("sub_"))
            .map(|r| {
                (
                    r.label.name.clone(),
                    r.label.address as u32,
                    r.label.size.map(|s| s as u32),
                )
            })
            .collect()
    }

    fn make(&mut self, cx: &mut Context<Self>) {
        let name = self.name.read(cx).value().trim().to_owned();
        if name.is_empty() {
            return self.say("Name the set first.", true, cx);
        }
        let functions = Self::functions(cx);
        if functions.is_empty() {
            return self.say(
                "This game has no named functions: load its ELF's symbols, or name functions in Disassembly, then make the set.",
                true,
                cx,
            );
        }
        self.busy = true;
        self.message = None;
        cx.notify();
        let from = cheats::game_key(cx);
        let weak = cx.entity().downgrade();
        read_ee_ram(cx, move |read, cx| {
            let result = read.and_then(|(base, data)| {
                let words: Vec<u32> = data
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .map(|c| u32::from_le_bytes(*c))
                    .collect();
                let mut made = Vec::new();
                for (fname, address, size) in &functions {
                    let Some(index) =
                        ((address & hooks::EE_MASK).checked_sub(base)).map(|o| (o / 4) as usize)
                    else {
                        continue;
                    };
                    let Some(rest) = words.get(index..) else {
                        continue;
                    };
                    if let Some(s) =
                        signatures::make(fname, signatures::function_words(rest, *size))
                    {
                        made.push(s);
                    }
                }
                if made.is_empty() {
                    return Err(
                        "None of the named functions is long enough to recognise.".to_owned()
                    );
                }
                let count = made.len();
                let set = SignatureSet {
                    name: name.clone(),
                    from,
                    signatures: made,
                };
                let path = folder().join(format!("{}.json", cheats::file_name_for(&name)));
                std::fs::create_dir_all(folder())
                    .and_then(|_| std::fs::write(&path, signatures::serialize(&set)))
                    .map_err(|e| e.to_string())?;
                Ok((path, count))
            });
            let _ = weak.update(cx, |this, cx| match result {
                Ok((path, count)) => {
                    this.sets = read_sets();
                    this.chosen = Some(path);
                    let skipped = functions.len() - count;
                    this.say(
                        format!(
                            "Made {} from {} named functions{}.",
                            cheats::plural(count, "signature"),
                            functions.len(),
                            if skipped > 0 {
                                format!("; {skipped} were too short or too plain to recognise")
                            } else {
                                String::new()
                            }
                        ),
                        false,
                        cx,
                    );
                }
                Err(e) => this.say(e, true, cx),
            });
        });
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let Some(set) = self
            .chosen
            .as_ref()
            .and_then(|c| self.sets.iter().find(|s| &s.0 == c))
            .and_then(|s| s.1.as_ref().ok())
            .cloned()
        else {
            return self.say("Choose a set to search for.", true, cx);
        };
        self.busy = true;
        self.message = None;
        self.matches.clear();
        cx.notify();
        let weak = cx.entity().downgrade();
        read_ee_ram(cx, move |read, cx| {
            let (base, data) = match read {
                Ok(r) => r,
                Err(e) => {
                    let _ = weak.update(cx, |this, cx| this.say(e, true, cx));
                    return;
                }
            };
            let task = cx
                .background_executor()
                .spawn(async move { signatures::find(&set.signatures, base, &data) });
            cx.spawn(async move |cx: &mut gpui_kit::AsyncApp| {
                let found = task.await;
                let _ = weak.update(cx, |this, cx| {
                    let unique = found.iter().filter(|m| m.places == 1).count();
                    this.matches = found;
                    this.say(
                        if this.matches.is_empty() {
                            "None of the set's functions is in this game.".to_owned()
                        } else {
                            format!(
                                "{} found once (named below); {} found in more than one place, so not named.",
                                cheats::plural(unique, "function"),
                                this.matches.len() - unique
                            )
                        },
                        false,
                        cx,
                    );
                });
            })
            .detach();
        });
    }

    /// Names each function found once that has no name of yours (nor this name already).
    fn add_labels(&mut self, cx: &mut Context<Self>) {
        let mut added = 0;
        let mut failed = None;
        for m in self.matches.iter().filter(|m| m.places == 1) {
            let named = labels::labels(cx)
                .and_then(|l| l.at("ee", u64::from(m.address)))
                .is_some_and(|r| r.label.name == m.name);
            if named || label_sets::user_label_at(cx, "ee", u64::from(m.address)).is_some() {
                continue;
            }
            match label_sets::set_user_label(cx, "ee", u64::from(m.address), &m.name) {
                Ok(()) => added += 1,
                Err(e) => failed = Some(e),
            }
        }
        match failed {
            Some(e) => self.say(e, true, cx),
            None => self.say(
                format!("Added {}.", cheats::plural(added, "label")),
                false,
                cx,
            ),
        }
    }
}

impl Focusable for SignatureView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

fn mono(text: impl Into<SharedString>, width: Option<f32>) -> gpui_kit::Div {
    div()
        .font_family("Consolas")
        .text_size(px(12.))
        .when_some(width, |d, w| d.w(px(w)).flex_none())
        .overflow_hidden()
        .whitespace_nowrap()
        .child(text.into())
}

impl Render for SignatureView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let connected = target::is_connected(cx);
        let idle = connected && !self.busy;
        let named = Self::functions(cx).len();
        let mut sets = div()
            .flex()
            .flex_col()
            .rounded(px(2.))
            .border_1()
            .border_color(rgba(0xffffff1a));
        for (i, (path, set)) in self.sets.iter().enumerate() {
            let file = path
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let chosen = self.chosen.as_ref() == Some(path);
            let detail = match set {
                Ok(s) => format!(
                    "{}{}",
                    cheats::plural(s.signatures.len(), "signature"),
                    if s.from.is_empty() {
                        String::new()
                    } else {
                        format!(", from {}", s.from)
                    }
                ),
                Err(e) => e.clone(),
            };
            let p = path.clone();
            sets = sets.child(
                div()
                    .id(("sig-set", i))
                    .flex()
                    .gap(px(12.))
                    .px(px(8.))
                    .py(px(3.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::list_hover()))
                    .when(chosen, |d| d.bg(theme::list_inactive_selection()))
                    .child(div().w(px(200.)).child(file))
                    .child(
                        div()
                            .text_color(if set.is_ok() {
                                theme::description_foreground()
                            } else {
                                rgb(ERROR)
                            })
                            .child(detail),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.chosen = Some(p.clone());
                        cx.notify();
                    })),
            );
        }
        if self.sets.is_empty() {
            sets = sets.child(div().p(px(8.)).child(note(
                "No sets yet: make one from a game whose functions are named.",
                None,
            )));
        }
        let mut table = div().flex().flex_col();
        for (i, m) in self.matches.iter().enumerate() {
            let address = m.address;
            let now = labels::labels(cx)
                .and_then(|l| l.at("ee", u64::from(address)))
                .map(|r| r.label.name.clone())
                .unwrap_or_default();
            table = table.child(
                div()
                    .id(("sig-match", i))
                    .flex()
                    .gap(px(10.))
                    .px(px(6.))
                    .py(px(1.))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::list_hover()))
                    .when(m.places > 1, |d| {
                        d.text_color(theme::description_foreground())
                    })
                    .child(mono(format!("{address:08X}"), Some(80.)))
                    .child(mono(m.name.clone(), Some(240.)))
                    .child(mono(
                        if m.places > 1 {
                            format!("{} places", m.places)
                        } else {
                            "once".into()
                        },
                        Some(80.),
                    ))
                    .child(mono(
                        if now.is_empty() {
                            String::new()
                        } else {
                            format!("now: {now}")
                        },
                        None,
                    ))
                    .on_click(move |_, window, cx| {
                        super::disassembly::show("ee", u64::from(address), window, cx)
                    }),
            );
        }
        let unique = self.matches.iter().any(|m| m.places == 1);
        div()
            .id("signatures")
            .track_focus(&self.focus)
            .size_full()
            .overflow_y_scroll()
            .p(px(18.))
            .bg(theme::editor_bg())
            .text_size(px(13.))
            .text_color(theme::foreground())
            .child(
                div()
                    .max_w(px(860.))
                    .flex()
                    .flex_col()
                    .gap(px(14.))
                    .child(
                        div()
                            .flex()
                            .items_baseline()
                            .gap(px(12.))
                            .child(div().text_size(px(20.)).font_weight(gpui_kit::FontWeight::SEMIBOLD).child("Function Signatures"))
                            .child(div().text_color(theme::description_foreground()).child(
                                "Names a game's functions from another game whose functions are named.",
                            )),
                    )
                    .child(heading("Make a set from this game"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(div().w(px(220.)).child(Input::new(&self.name).small()))
                            .child(
                                tool("sig-make", icons::ADD, "Make From Named Functions", idle && named > 0)
                                    .tooltip(|w, cx| Tooltip::new("Each named function becomes a signature").build(w, cx))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if idle && named > 0 {
                                            this.make(cx)
                                        }
                                    })),
                            )
                            .child(note(format!("{} named in this game", cheats::plural(named, "function")), None)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(heading("Search this game for a set"))
                            .child(div().flex_1())
                            .child(tool("sig-refresh", icons::REFRESH, "Refresh", true).on_click(cx.listener(|this, _, _, cx| {
                                this.sets = read_sets();
                                cx.notify();
                            })))
                            .child(tool("sig-folder", icons::FOLDER_OPENED, "Open Folder", true).on_click(|_, _, _| {
                                let _ = std::fs::create_dir_all(folder());
                                let _ = std::process::Command::new("explorer").arg(folder()).spawn();
                            })),
                    )
                    .child(sets)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                tool("sig-search", icons::SEARCH, if self.busy { "Working…" } else { "Search" }, idle && self.chosen.is_some())
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if idle {
                                            this.search(cx)
                                        }
                                    })),
                            )
                            .child(
                                tool("sig-label", icons::TAG, "Add Labels", unique && !self.busy)
                                    .tooltip(|w, cx| {
                                        Tooltip::new("Name each function found once, where you have not named it").build(w, cx)
                                    })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if unique {
                                            this.add_labels(cx)
                                        }
                                    })),
                            ),
                    )
                    .when(!connected, |d| d.child(note("Start a game to make or search for signatures.", None)))
                    .when_some(self.message.clone(), |d, (text, bad)| d.child(note(text, Some(if bad { ERROR } else { GOOD }))))
                    .when(!self.matches.is_empty(), |d| {
                        d.child(
                            div()
                                .id("sig-matches")
                                .max_h(px(420.))
                                .overflow_y_scroll()
                                .rounded(px(2.))
                                .border_1()
                                .border_color(rgba(0xffffff1a))
                                .child(table),
                        )
                    })
                    .child(note(
                        "Jump targets, lui halves and the offsets that go with them, and gp offsets are left out of each signature, so a function still matches where another game linked it elsewhere. Click a match to see it in Disassembly.",
                        None,
                    )),
            )
    }
}
