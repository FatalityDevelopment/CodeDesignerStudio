//! Output channels, as `web/src/platform/output.ts`: features append lines to a named channel; the Output panel
//! shows one channel at a time.

use gpui_kit::{App, Global, SharedString};

pub const MAIN_CHANNEL: &str = "Code Designer Studio";

#[derive(Default)]
pub struct Channels {
    pub channels: Vec<(SharedString, Vec<SharedString>)>,
}

impl Global for Channels {}

pub fn timestamp() -> String {
    // Local wall time from the Windows clock, without a date crate.
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs() as i64 + local_offset_seconds();
    let (h, m, s) = (
        (secs / 3600).rem_euclid(24),
        (secs / 60).rem_euclid(60),
        secs.rem_euclid(60),
    );
    format!("{h:02}:{m:02}:{s:02}.{:03}", now.subsec_millis())
}

#[cfg(windows)]
pub fn local_offset_seconds() -> i64 {
    #[repr(C)]
    struct TimeZoneInformation {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: [u16; 8],
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: [u16; 8],
        daylight_bias: i32,
    }
    unsafe extern "system" {
        fn GetTimeZoneInformation(info: *mut TimeZoneInformation) -> u32;
    }
    let mut info: TimeZoneInformation = unsafe { std::mem::zeroed() };
    let id = unsafe { GetTimeZoneInformation(&mut info) };
    let bias = info.bias
        + if id == 2 {
            info.daylight_bias
        } else {
            info.standard_bias
        };
    -(bias as i64) * 60
}

#[cfg(not(windows))]
pub fn local_offset_seconds() -> i64 {
    0
}

pub fn append(cx: &mut App, channel: &str, line: impl Into<SharedString>) {
    let channels = cx.default_global::<Channels>();
    let line = line.into();
    match channels
        .channels
        .iter_mut()
        .find(|(name, _)| name == channel)
    {
        Some((_, lines)) => lines.push(line),
        None => channels
            .channels
            .push((SharedString::from(channel.to_owned()), vec![line])),
    }
    cx.refresh_windows();
}

/// A timestamped `[info]` line in the main channel ("2026-12-13 18:46:51.014 [info] ..." in the web build).
pub fn log(cx: &mut App, message: impl AsRef<str>) {
    let message = message.as_ref();
    let line = if message.starts_with('[') {
        format!("{} {message}", timestamp())
    } else {
        format!("{} [info] {message}", timestamp())
    };
    append(cx, MAIN_CHANNEL, line);
}

pub fn clear(cx: &mut App, channel: &str) {
    if let Some((_, lines)) = cx
        .default_global::<Channels>()
        .channels
        .iter_mut()
        .find(|(name, _)| name == channel)
    {
        lines.clear();
    }
    cx.refresh_windows();
}
