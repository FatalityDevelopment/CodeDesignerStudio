//! Controller input for each port, from its sources (`consoleService.ts`'s `sendInput`): the emulator takes a port's
//! whole state at once, so what the keyboard and gamepads hold (the Game view) and what the virtual controller
//! presses are kept apart and sent together, the virtual controller's controls winning. What was sent last is what
//! the Controller lights up.

use std::collections::HashMap;

use gpui_kit::{App, Global};

use super::{cdp::pb, target};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The keyboard and gamepads, through the Game view.
    Devices,
    /// The Controller editor's clicks, drags and keys.
    Virtual,
}

type Controls = HashMap<String, f64>;

#[derive(Default)]
struct Inputs {
    devices: HashMap<String, Controls>,
    virtual_: HashMap<String, Controls>,
    sent: HashMap<String, Controls>,
    /// Pointer controls held on each port (the DS's pen on its touch screen), sent with the controls.
    pointers: HashMap<String, HashMap<String, pb::Pointer>>,
}

impl Global for Inputs {}

/// The two sources together: the virtual controller's controls win over the devices'.
fn merge(devices: Option<&Controls>, virtual_: Option<&Controls>) -> Controls {
    let mut merged = devices.cloned().unwrap_or_default();
    if let Some(v) = virtual_ {
        merged.extend(v.iter().map(|(k, v)| (k.clone(), *v)));
    }
    merged
}

/// Sets what `source` holds on `port`, and sends the port's state when it changed.
pub fn send(cx: &mut App, port: &str, controls: Controls, source: Source) {
    let inputs = cx.default_global::<Inputs>();
    match source {
        Source::Devices => inputs.devices.insert(port.to_owned(), controls),
        Source::Virtual => inputs.virtual_.insert(port.to_owned(), controls),
    };
    let merged = merge(inputs.devices.get(port), inputs.virtual_.get(port));
    if inputs.sent.get(port) == Some(&merged) {
        return;
    }
    inputs.sent.insert(port.to_owned(), merged.clone());
    let pointers = inputs.pointers.get(port).cloned().unwrap_or_default();
    set(cx, port, merged, pointers);
}

/// Puts a pointer control down (`Some`, in the screen's pixels) or lifts it (`None`), and sends the port's state.
pub fn send_pointer(cx: &mut App, port: &str, control: &str, pointer: Option<pb::Pointer>) {
    let inputs = cx.default_global::<Inputs>();
    let held = inputs.pointers.entry(port.to_owned()).or_default();
    match pointer {
        Some(p) => held.insert(control.to_owned(), p),
        None => held.remove(control),
    };
    let pointers = held.clone();
    let controls = inputs
        .sent
        .get(port)
        .cloned()
        .unwrap_or_else(|| merge(inputs.devices.get(port), inputs.virtual_.get(port)));
    set(cx, port, controls, pointers);
}

/// Sends a port's whole state: the emulator takes it at once.
fn set(cx: &mut App, port: &str, controls: Controls, pointers: HashMap<String, pb::Pointer>) {
    let request = pb::SetInputRequest {
        port: port.to_owned(),
        controls,
        pointers,
        ..Default::default()
    };
    target::call(
        cx,
        "Input.Set",
        |c| async move { c.input_client().set(request).await },
        |_, _| {},
    );
    cx.refresh_windows();
}

/// What was last sent for `port`.
pub fn sent(cx: &App, port: &str) -> Controls {
    cx.try_global::<Inputs>()
        .and_then(|i| i.sent.get(port).cloned())
        .unwrap_or_default()
}

/// Forgets every port's state (a new connection starts from nothing held).
pub fn reset(cx: &mut App) {
    if cx.has_global::<Inputs>() {
        cx.set_global(Inputs::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_virtual_controller_wins() {
        let devices = Controls::from([("cross".into(), 1.), ("l-stick-x".into(), 128.)]);
        let virtual_ = Controls::from([("l-stick-x".into(), 255.), ("start".into(), 1.)]);
        let merged = merge(Some(&devices), Some(&virtual_));
        assert_eq!(merged.get("cross"), Some(&1.));
        assert_eq!(merged.get("l-stick-x"), Some(&255.));
        assert_eq!(merged.get("start"), Some(&1.));
        assert!(merge(None, None).is_empty());
    }
}
