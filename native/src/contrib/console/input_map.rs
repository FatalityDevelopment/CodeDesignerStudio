//! How the keyboard and gamepads drive a console's controller ports (`web/src/contrib/console/inputMap.ts`).
//! Bindings are kept per console and port in the `console.controllers` setting; without one, defaults map by
//! control id, so they fit every pad (X is the PlayStation's cross, Nintendo's A and the Xbox's A; the Xbox's
//! triggers sit where the PlayStation's L2/R2 do, its White and Black where L1/R1 do). Gamepads are read as the
//! standard layout; gamepad n drives port n+1. The game view plays with them and Console Setup edits them.

use std::collections::{HashMap, HashSet};

use gpui_kit::App;
use serde_json::{Map, Value};

use super::cdp::pb;
use crate::platform::configuration;

// ── Bindings (`inputMap.ts`) ─────────────────────────────────────────────────

/// Keys (as the web build names them, `KeyboardEvent.code`) to candidate control ids: the first the device has.
const DEFAULT_KEYS: &[(&str, &[&str])] = &[
    ("ArrowUp", &["up", "dpad-up"]),
    ("ArrowDown", &["down", "dpad-down"]),
    ("ArrowLeft", &["left", "dpad-left"]),
    ("ArrowRight", &["right", "dpad-right"]),
    ("KeyX", &["cross", "a"]),
    ("KeyC", &["circle", "b"]),
    ("KeyZ", &["square", "y"]),
    ("KeyS", &["triangle", "x"]),
    ("KeyQ", &["l1", "l", "white"]),
    ("KeyE", &["r1", "r", "black"]),
    ("KeyV", &["c"]),
    ("Digit1", &["l2", "zl", "z", "lt"]),
    ("Digit3", &["r2", "zr", "rt"]),
    ("KeyI", &["cup"]),
    ("KeyK", &["cdown"]),
    ("KeyJ", &["cleft"]),
    ("KeyL", &["cright"]),
    ("Enter", &["start"]),
    ("ShiftRight", &["select", "back", "mode"]),
    ("Backspace", &["select", "back", "mode"]),
    ("KeyA", &["l3", "ls"]),
    ("KeyD", &["r3", "rs"]),
];

/// Keys for the buttons none of the above names, in the order the device lists them.
const SPARE_KEYS: &[&str] = &[
    "KeyF", "KeyG", "KeyB", "KeyN", "KeyT", "KeyY", "KeyH", "KeyU", "KeyO", "KeyP",
];

/// The standard gamepad layout's buttons (`b<n>`), sticks (`a<n>`) and stick halves (`a<n>+`, `a<n>-`: a stick that
/// presses buttons, the Nintendo 64's C buttons) to candidate control ids.
const DEFAULT_GAMEPAD: &[(&str, &[&str])] = &[
    ("b0", &["cross", "a"]),
    ("b1", &["circle", "b"]),
    ("b2", &["square", "y"]),
    ("b3", &["triangle", "x"]),
    ("b4", &["l1", "l", "white"]),
    ("b5", &["r1", "r", "black"]),
    ("b6", &["l2", "zl", "z", "lt"]),
    ("b7", &["r2", "zr", "rt", "c"]),
    ("b8", &["select", "back", "mode"]),
    ("b9", &["start"]),
    ("b10", &["l3", "ls"]),
    ("b11", &["r3", "rs"]),
    ("b12", &["up", "dpad-up"]),
    ("b13", &["down", "dpad-down"]),
    ("b14", &["left", "dpad-left"]),
    ("b15", &["right", "dpad-right"]),
    ("a0", &["l-stick-x", "stick-x", "stick_x", "lx"]),
    ("a1", &["l-stick-y", "stick-y", "stick_y", "ly"]),
    ("a2", &["r-stick-x", "c-stick-x", "c_x", "rx"]),
    ("a3", &["r-stick-y", "c-stick-y", "c_y", "ry"]),
    ("a2-", &["cleft"]),
    ("a2+", &["cright"]),
    ("a3-", &["cup"]),
    ("a3+", &["cdown"]),
];

const DEAD_ZONE: f64 = 0.2;

pub fn is_axis(c: &pb::InputControl) -> bool {
    c.kind == pb::InputControlKind::Axis as i32 || c.kind == pb::InputControlKind::Trigger as i32
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bindings {
    pub keyboard: HashMap<String, String>,
    pub gamepad: HashMap<String, String>,
}

/// The defaults resolved against a device: each input bound to the first candidate the device has.
pub fn default_bindings(device: &pb::InputDevice) -> Bindings {
    // A stick's axis binds an axis; a key or a pad button binds a button, or a trigger (pressed all the way).
    let has = |id: &str, axis: bool| {
        device.controls.iter().any(|c| {
            c.id == id
                && if axis {
                    c.kind == pb::InputControlKind::Axis as i32
                } else {
                    !is_axis(c) || c.kind == pb::InputControlKind::Trigger as i32
                }
        })
    };
    let pick = |table: &[(&str, &[&str])], axis_inputs: bool| -> HashMap<String, String> {
        table
            .iter()
            .filter_map(|(input, ids)| {
                let axis = axis_inputs && input.starts_with('a') && !input.ends_with(['+', '-']);
                ids.iter()
                    .find(|id| has(id, axis))
                    .map(|id| (input.to_string(), id.to_string()))
            })
            .collect()
    };
    let mut keyboard = pick(DEFAULT_KEYS, false);
    // A button with an id the tables do not know still gets a key.
    let unbound: Vec<&str> = device
        .controls
        .iter()
        .filter(|c| c.kind == pb::InputControlKind::Button as i32)
        .map(|c| c.id.as_str())
        .filter(|id| !keyboard.values().any(|bound| bound == id))
        .collect();
    for (id, key) in unbound.into_iter().zip(SPARE_KEYS) {
        keyboard.insert(key.to_string(), id.to_owned());
    }
    Bindings {
        keyboard,
        gamepad: pick(DEFAULT_GAMEPAD, true),
    }
}

/// A port's bindings: the open console workspace's for this console, else what `console.controllers` saved for
/// this console and port, else the defaults.
pub fn bindings_for(
    cx: &App,
    system: &str,
    port: &pb::InputPort,
    device: &pb::InputDevice,
) -> Bindings {
    let defaults = default_bindings(device);
    // The open console workspace's bindings for this console take the place of the settings'.
    let saved = match super::workspace::controllers_for(cx, system) {
        Some(ports) => serde_json::json!({ system: ports }),
        None => configuration::get(cx, "console.controllers"),
    };
    let table = |kind: &str| -> Option<HashMap<String, String>> {
        let t = saved.get(system)?.get(&port.id)?.get(kind)?.as_object()?;
        Some(
            t.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect(),
        )
    };
    Bindings {
        keyboard: table("keyboard").unwrap_or(defaults.keyboard),
        gamepad: table("gamepad").unwrap_or(defaults.gamepad),
    }
}

/// A gamepad's state as bindings name its inputs: pressed buttons, and axes -1..1 (down and right positive).
#[derive(Default, Clone, Debug, PartialEq)]
pub struct PadState {
    pub buttons: HashSet<u32>,
    pub axes: Vec<f64>,
}

/// The control values a device gets from held keys and a gamepad (`controlValues`): buttons 0 or 1, axes scaled into
/// the control's range (centre when untouched). Every control is included, so a state replaces the last.
pub fn control_values(
    device: &pb::InputDevice,
    bindings: &Bindings,
    keys: &HashSet<String>,
    pad: Option<&PadState>,
) -> HashMap<String, f64> {
    let mut values = HashMap::new();
    for c in &device.controls {
        if is_axis(c) {
            let rest = if c.kind == pb::InputControlKind::Trigger as i32 {
                c.min
            } else {
                ((c.min + c.max) / 2.).floor()
            };
            values.insert(c.id.clone(), rest);
        } else if c.kind == pb::InputControlKind::Button as i32 {
            values.insert(c.id.clone(), 0.);
        }
    }
    let control = |id: &str| device.controls.iter().find(|c| c.id == id);
    for (code, id) in &bindings.keyboard {
        if keys.contains(code)
            && values.contains_key(id)
            && let Some(c) = control(id)
        {
            values.insert(id.clone(), if is_axis(c) { c.max } else { 1. });
        }
    }
    if let Some(pad) = pad {
        for (input, id) in &bindings.gamepad {
            let Some(c) = control(id) else { continue };
            let (kind, rest) = input.split_at(1);
            let (num, half) = match rest.strip_suffix('+') {
                Some(n) => (n, Some(true)),
                None => match rest.strip_suffix('-') {
                    Some(n) => (n, Some(false)),
                    None => (rest, None),
                },
            };
            let Ok(n) = num.parse::<u32>() else { continue };
            if kind == "b" {
                if pad.buttons.contains(&n) {
                    values.insert(id.clone(), if is_axis(c) { c.max } else { 1. });
                }
            } else if kind == "a" {
                let v = pad.axes.get(n as usize).copied().unwrap_or(0.);
                match half {
                    Some(positive) => {
                        let amount = if positive { v.max(0.) } else { (-v).max(0.) };
                        if amount > 0. {
                            values.insert(
                                id.clone(),
                                if is_axis(c) {
                                    c.min + amount * (c.max - c.min)
                                } else {
                                    1.
                                },
                            );
                        }
                    }
                    None if is_axis(c) => {
                        values.insert(
                            id.clone(),
                            (c.min + (v + 1.) / 2. * (c.max - c.min)).round(),
                        );
                    }
                    None => {}
                }
            }
        }
    }
    values
}

/// A GPUI key as the web build's `KeyboardEvent.code` (what bindings are saved as).
pub fn key_code(key: &str) -> Option<String> {
    Some(match key {
        "up" => "ArrowUp".into(),
        "down" => "ArrowDown".into(),
        "left" => "ArrowLeft".into(),
        "right" => "ArrowRight".into(),
        "enter" => "Enter".into(),
        "backspace" => "Backspace".into(),
        "space" => "Space".into(),
        "tab" => "Tab".into(),
        "delete" => "Delete".into(),
        "insert" => "Insert".into(),
        "home" => "Home".into(),
        "end" => "End".into(),
        "pageup" => "PageUp".into(),
        "pagedown" => "PageDown".into(),
        "-" => "Minus".into(),
        "=" => "Equal".into(),
        "[" => "BracketLeft".into(),
        "]" => "BracketRight".into(),
        "\\" => "Backslash".into(),
        ";" => "Semicolon".into(),
        "'" => "Quote".into(),
        "," => "Comma".into(),
        "." => "Period".into(),
        "/" => "Slash".into(),
        "`" => "Backquote".into(),
        k if k.len() >= 2
            && k.starts_with('f')
            && k[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) =>
        {
            k.to_uppercase()
        }
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_alphabetic()) => {
            format!("Key{}", k.to_uppercase())
        }
        k if k.len() == 1 && k.chars().all(|c| c.is_ascii_digit()) => format!("Digit{k}"),
        _ => return None,
    })
}

// ── Gamepads ─────────────────────────────────────────────────────────────────

/// Gamepads through gilrs (XInput on Windows), read as the standard layout the bindings name.
pub struct Pads {
    pub gilrs: Option<gilrs::Gilrs>,
}

impl Pads {
    pub fn new() -> Self {
        Self {
            gilrs: gilrs::Gilrs::new().ok(),
        }
    }

    /// Each connected pad's name, in order.
    pub fn names(&self) -> Vec<String> {
        self.gilrs
            .as_ref()
            .map(|g| g.gamepads().map(|(_, p)| p.name().to_owned()).collect())
            .unwrap_or_default()
    }

    /// Each connected pad's state, in order (pad n plays port n).
    pub fn read(&mut self) -> Vec<PadState> {
        use gilrs::{Axis, Button};
        let Some(g) = self.gilrs.as_mut() else {
            return Vec::new();
        };
        while g.next_event().is_some() {}
        const BUTTONS: [Button; 16] = [
            Button::South,
            Button::East,
            Button::West,
            Button::North,
            Button::LeftTrigger,
            Button::RightTrigger,
            Button::LeftTrigger2,
            Button::RightTrigger2,
            Button::Select,
            Button::Start,
            Button::LeftThumb,
            Button::RightThumb,
            Button::DPadUp,
            Button::DPadDown,
            Button::DPadLeft,
            Button::DPadRight,
        ];
        g.gamepads()
            .map(|(_, pad)| {
                let buttons = BUTTONS
                    .iter()
                    .enumerate()
                    .filter(|(_, b)| pad.is_pressed(**b))
                    .map(|(i, _)| i as u32)
                    .collect();
                // The standard layout's Y axes point down; gilrs's point up.
                let axis = |a: Axis, flip: bool| {
                    let v = pad.value(a) as f64 * if flip { -1. } else { 1. };
                    if v.abs() < DEAD_ZONE { 0. } else { v }
                };
                PadState {
                    buttons,
                    axes: vec![
                        axis(Axis::LeftStickX, false),
                        axis(Axis::LeftStickY, true),
                        axis(Axis::RightStickX, false),
                        axis(Axis::RightStickY, true),
                    ],
                }
            })
            .collect()
    }
}

/// Saves a port's bindings in the open console workspace when it is this console's, else in `console.controllers`
/// (None restores the defaults).
pub fn save_bindings(cx: &mut App, system: &str, port: &str, bindings: Option<&Bindings>) {
    // Into the open console workspace when it is this console's.
    let as_json = bindings.map(|b| {
        let table = |t: &HashMap<String, String>| {
            Value::Object(
                t.iter()
                    .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                    .collect::<Map<_, _>>(),
            )
        };
        serde_json::json!({ "keyboard": table(&b.keyboard), "gamepad": table(&b.gamepad) })
    });
    if super::workspace::save_controllers(cx, system, port, as_json) {
        return;
    }
    let mut all = configuration::get(cx, "console.controllers")
        .as_object()
        .cloned()
        .unwrap_or_default();
    let mut for_system = all
        .get(system)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    match bindings {
        Some(b) => {
            let table = |t: &HashMap<String, String>| {
                Value::Object(
                    t.iter()
                        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
                        .collect::<Map<_, _>>(),
                )
            };
            let mut entry = Map::new();
            entry.insert("keyboard".into(), table(&b.keyboard));
            entry.insert("gamepad".into(), table(&b.gamepad));
            for_system.insert(port.into(), Value::Object(entry));
        }
        None => {
            for_system.remove(port);
        }
    }
    if for_system.is_empty() {
        all.remove(system);
    } else {
        all.insert(system.into(), Value::Object(for_system));
    }
    configuration::update(cx, "console.controllers", Value::Object(all));
}

/// The bindings with one input bound to `control`, taking it off any other input of the same kind.
pub fn rebind(bindings: &Bindings, gamepad: bool, input: &str, control: &str) -> Bindings {
    let mut next = bindings.clone();
    let table = if gamepad {
        &mut next.gamepad
    } else {
        &mut next.keyboard
    };
    table.retain(|_, c| c != control);
    table.insert(input.into(), control.into());
    next
}

pub fn unbind(bindings: &Bindings, control: &str) -> Bindings {
    let mut next = bindings.clone();
    next.keyboard.retain(|_, c| c != control);
    next.gamepad.retain(|_, c| c != control);
    next
}

/// The input bound to a control, for showing (the first in name order when several are).
pub fn input_for<'a>(table: &'a HashMap<String, String>, control: &str) -> Option<&'a str> {
    let mut inputs: Vec<&String> = table
        .iter()
        .filter(|(_, c)| *c == control)
        .map(|(i, _)| i)
        .collect();
    inputs.sort();
    inputs.first().map(|s| s.as_str())
}

/// A gamepad input's name for people: "Button 0", "Axis 1 +".
pub fn gamepad_input_name(input: &str) -> String {
    let (kind, rest) = input.split_at(input.len().min(1));
    let (num, half) = match rest.strip_suffix(['+', '-']) {
        Some(n) => (n, &rest[n.len()..]),
        None => (rest, ""),
    };
    if num.is_empty() || !num.chars().all(|c| c.is_ascii_digit()) {
        return input.into();
    }
    match kind {
        "b" => format!("Button {num}"),
        "a" if half.is_empty() => format!("Axis {num}"),
        "a" => format!("Axis {num} {half}"),
        _ => input.into(),
    }
}

/// A key code's name for people: "KeyX" is "X", "ArrowUp" is "↑".
pub fn key_name(code: &str) -> String {
    match code {
        "ArrowUp" => return "↑".into(),
        "ArrowDown" => return "↓".into(),
        "ArrowLeft" => return "←".into(),
        "ArrowRight" => return "→".into(),
        _ => {}
    }
    let name = code
        .strip_prefix("Key")
        .or_else(|| code.strip_prefix("Digit"))
        .unwrap_or(code);
    for side in ["Left", "Right"] {
        if let Some(base) = name.strip_suffix(side)
            && !base.is_empty()
        {
            return format!("{base} {side}");
        }
    }
    name.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn control(id: &str, kind: pb::InputControlKind, min: f64, max: f64) -> pb::InputControl {
        pb::InputControl {
            id: id.into(),
            name: id.into(),
            kind: kind as i32,
            min,
            max,
            pressure: false,
        }
    }

    fn dualshock() -> pb::InputDevice {
        pb::InputDevice {
            id: "dualshock2".into(),
            name: "DualShock 2".into(),
            controls: vec![
                control("cross", pb::InputControlKind::Button, 0., 1.),
                control("up", pb::InputControlKind::Button, 0., 1.),
                control("start", pb::InputControlKind::Button, 0., 1.),
                control("l-stick-x", pb::InputControlKind::Axis, 0., 255.),
                control("l2", pb::InputControlKind::Button, 0., 1.),
            ],
        }
    }

    #[test]
    fn edits_and_names_bindings() {
        let b = default_bindings(&dualshock());
        let moved = rebind(&b, false, "KeyP", "cross");
        assert_eq!(input_for(&moved.keyboard, "cross"), Some("KeyP"));
        assert!(!moved.keyboard.contains_key("KeyX"));
        assert_eq!(input_for(&unbind(&moved, "cross").keyboard, "cross"), None);
        assert_eq!(gamepad_input_name("b12"), "Button 12");
        assert_eq!(gamepad_input_name("a1+"), "Axis 1 +");
        assert_eq!(gamepad_input_name("a0"), "Axis 0");
        assert_eq!(key_name("KeyX"), "X");
        assert_eq!(key_name("Digit1"), "1");
        assert_eq!(key_name("ArrowUp"), "↑");
        assert_eq!(key_name("ShiftRight"), "Shift Right");
    }

    #[test]
    fn binds_every_xbox_control_by_default() {
        use pb::InputControlKind::{Axis, Button, Trigger};
        let ids = [
            ("a", Button),
            ("b", Button),
            ("x", Button),
            ("y", Button),
            ("black", Button),
            ("white", Button),
            ("lt", Trigger),
            ("rt", Trigger),
            ("up", Button),
            ("down", Button),
            ("left", Button),
            ("right", Button),
            ("start", Button),
            ("back", Button),
            ("ls", Button),
            ("rs", Button),
            ("lx", Axis),
            ("ly", Axis),
            ("rx", Axis),
            ("ry", Axis),
        ];
        let duke = pb::InputDevice {
            id: "duke".into(),
            name: "Xbox Controller".into(),
            controls: ids
                .iter()
                .map(|(id, kind)| control(id, *kind, 0., 1.))
                .collect(),
        };
        let b = default_bindings(&duke);
        let pad: HashSet<&str> = b.gamepad.values().map(String::as_str).collect();
        for (id, _) in ids {
            assert!(pad.contains(id), "no gamepad input for {id}");
        }
        let keys: HashSet<&str> = b.keyboard.values().map(String::as_str).collect();
        for id in [
            "a", "b", "x", "y", "lt", "rt", "white", "black", "back", "start", "ls", "rs", "up",
        ] {
            assert!(keys.contains(id), "no key for {id}");
        }
    }

    #[test]
    fn binds_defaults_to_the_controls_a_device_has() {
        let b = default_bindings(&dualshock());
        assert_eq!(b.keyboard.get("KeyX").map(String::as_str), Some("cross"));
        assert_eq!(b.keyboard.get("ArrowUp").map(String::as_str), Some("up"));
        assert_eq!(b.keyboard.get("Digit1").map(String::as_str), Some("l2"));
        assert_eq!(b.gamepad.get("a0").map(String::as_str), Some("l-stick-x"));
        assert!(!b.keyboard.contains_key("KeyC"), "no circle on this device");
    }

    /// Every console's controls as PX86 describes them ('*' an axis, '^' a trigger).
    const PX86: &[(&str, &str)] = &[
        ("gb", "up right down left b a select start"),
        ("gba", "up right down left b a select start l r"),
        ("snes", "up right down left x a b y select start l r"),
        ("genesis", "up down left right a b c start x y z mode"),
        ("saturn", "up down left right a b c start x y z l r"),
        (
            "n64",
            "up right down left cup b a cleft start l z r cdown cright stick-x* stick-y*",
        ),
        (
            "gc",
            "a b x y z start up down left right stick_x* stick_y* c_x* c_y* l^ r^",
        ),
        (
            "dreamcast",
            "a b x y start up down left right stick_x* stick_y* l^ r^",
        ),
        (
            "xbox",
            "up down left right start back l3 r3 a b x y black white lt^ rt^ lx* ly* rx* ry*",
        ),
    ];

    fn device(controls: &str) -> pb::InputDevice {
        pb::InputDevice {
            id: "pad".into(),
            name: "Pad".into(),
            controls: controls
                .split(' ')
                .map(|c| match (c.strip_suffix('*'), c.strip_suffix('^')) {
                    (Some(id), _) => control(id, pb::InputControlKind::Axis, 0., 255.),
                    (_, Some(id)) => control(id, pb::InputControlKind::Trigger, 0., 255.),
                    _ => control(c, pb::InputControlKind::Button, 0., 1.),
                })
                .collect(),
        }
    }

    #[test]
    fn binds_every_control_px86_describes() {
        for (console, controls) in PX86 {
            let d = device(controls);
            let b = default_bindings(&d);
            for c in &d.controls {
                assert!(
                    b.gamepad.values().any(|id| *id == c.id),
                    "{console}: no gamepad input for {}",
                    c.id
                );
                assert!(
                    c.kind == pb::InputControlKind::Axis as i32
                        || b.keyboard.values().any(|id| *id == c.id),
                    "{console}: no key for {}",
                    c.id
                );
            }
        }
    }

    #[test]
    fn a_button_with_an_unknown_id_still_gets_a_key() {
        let b = default_bindings(&device("a turbo paddle-1"));
        assert_eq!(b.keyboard["KeyF"], "turbo");
        assert_eq!(b.keyboard["KeyG"], "paddle-1");
    }

    #[test]
    fn the_right_stick_presses_the_c_buttons() {
        let d = device(PX86.iter().find(|(c, _)| *c == "n64").unwrap().1);
        let b = default_bindings(&d);
        let pad = PadState {
            buttons: HashSet::new(),
            axes: vec![0., 0., -1., 1.],
        };
        let v = control_values(&d, &b, &HashSet::new(), Some(&pad));
        assert_eq!((v["cleft"], v["cright"]), (1., 0.));
        assert_eq!((v["cup"], v["cdown"]), (0., 1.));
    }

    #[test]
    fn turns_keys_and_pads_into_control_values() {
        let device = dualshock();
        let bindings = default_bindings(&device);
        let keys: HashSet<String> = ["KeyX".to_owned()].into();
        let v = control_values(&device, &bindings, &keys, None);
        assert_eq!(v["cross"], 1.);
        assert_eq!(v["start"], 0.);
        assert_eq!(
            v["l-stick-x"], 127.,
            "a stick rests in the middle, rounded down"
        );
        let pad = PadState {
            buttons: [9].into(),
            axes: vec![1.0],
        };
        let v = control_values(&device, &bindings, &HashSet::new(), Some(&pad));
        assert_eq!(v["start"], 1.);
        assert_eq!(v["l-stick-x"], 255.);
        assert_eq!(key_code("x").as_deref(), Some("KeyX"));
        assert_eq!(key_code("1").as_deref(), Some("Digit1"));
        assert_eq!(key_code("up").as_deref(), Some("ArrowUp"));
    }
}
