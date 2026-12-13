//! Discord presence, as Code Designer's: the workbench (`web/src/contrib/presence`) says what to show, and this
//! puts it on Discord over Discord's local pipe (`\\.\pipe\discord-ipc-N`), the way Discord's own SDK does.
//!
//! The workbench posts `<application id>\n<activity JSON>` (an empty activity clears it) through the window's
//! `ipc`. A thread keeps the latest and sends it to Discord; when Discord is not running, or closes, it tries again
//! every few seconds, so presence shows once Discord starts. Closing Studio clears it (Discord drops a closed
//! pipe's activity).

use std::fs::{File, OpenOptions};
use std::io::{Read, Write};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::thread::JoinHandle;
use std::time::Duration;

const RETRY: Duration = Duration::from_secs(10);
/// The most the workbench may send: an activity is a few hundred bytes.
const MAX_MESSAGE: usize = 8 * 1024;
const OP_HANDSHAKE: u32 = 0;
const OP_FRAME: u32 = 1;

/// What the workbench asked to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Presence {
    pub application_id: String,
    /// The activity as JSON; `None` clears it.
    pub activity: Option<String>,
}

/// Reads the workbench's message; `None` when it is not one.
pub fn parse(message: &str) -> Option<Presence> {
    if message.len() > MAX_MESSAGE {
        return None;
    }
    let (id, activity) = message.split_once('\n')?;
    let id = id.trim();
    if !(5..=24).contains(&id.len()) || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let activity = activity.trim();
    if !(activity.is_empty() || (activity.starts_with('{') && activity.ends_with('}'))) {
        return None;
    }
    Some(Presence {
        application_id: id.to_string(),
        activity: (!activity.is_empty()).then(|| activity.to_string()),
    })
}

/// The thread that talks to Discord; dropping the sender ends it.
pub fn start() -> (Sender<Presence>, JoinHandle<()>) {
    let (tx, rx) = channel();
    let thread = std::thread::spawn(move || run(rx));
    (tx, thread)
}

fn run(rx: Receiver<Presence>) {
    let mut wanted: Option<Presence> = None;
    let mut pipe: Option<(File, String)> = None;
    let mut nonce = 0u64;
    // Whether Discord has what is wanted now.
    let mut sent = true;
    loop {
        let message = if sent {
            rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
        } else {
            rx.recv_timeout(RETRY)
        };
        match message {
            Ok(p) => {
                // Only the latest matters.
                wanted = Some(rx.try_iter().last().unwrap_or(p));
                sent = false;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        let Some(want) = &wanted else {
            sent = true;
            continue;
        };
        // Another application: Discord shows a pipe's activity as the application it shook hands as.
        if pipe
            .as_ref()
            .is_some_and(|(_, id)| *id != want.application_id)
        {
            pipe = None;
        }
        if pipe.is_none() {
            pipe = connect(&want.application_id).map(|f| (f, want.application_id.clone()));
        }
        let Some((file, _)) = pipe.as_mut() else {
            continue;
        };
        nonce += 1;
        if set_activity(file, want.activity.as_deref(), nonce).is_ok() {
            sent = true;
        } else {
            pipe = None;
        }
    }
}

/// Opens Discord's pipe and shakes hands as the application; `None` when Discord is not running.
fn connect(application_id: &str) -> Option<File> {
    (0..10).find_map(|n| {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(format!(r"\\.\pipe\discord-ipc-{n}"))
            .ok()?;
        let hello = format!("{{\"v\":1,\"client_id\":\"{application_id}\"}}");
        write_frame(&mut file, OP_HANDSHAKE, &hello).ok()?;
        // READY, or an error (an unknown application) that closes the pipe.
        let (op, body) = read_frame(&mut file).ok()?;
        (op == OP_FRAME && body.contains("\"READY\"")).then_some(file)
    })
}

fn set_activity(file: &mut File, activity: Option<&str>, nonce: u64) -> std::io::Result<()> {
    write_frame(
        file,
        OP_FRAME,
        &activity_command(std::process::id(), activity, nonce),
    )?;
    // Discord answers every command; an error answer leaves the pipe usable.
    read_frame(file).map(|_| ())
}

/// The SET_ACTIVITY command; with no activity it clears ours.
pub fn activity_command(pid: u32, activity: Option<&str>, nonce: u64) -> String {
    let activity = activity.map_or(String::new(), |a| format!(",\"activity\":{a}"));
    format!(
        "{{\"cmd\":\"SET_ACTIVITY\",\"args\":{{\"pid\":{pid}{activity}}},\"nonce\":\"{nonce}\"}}"
    )
}

/// A frame: its op and length (little-endian), then its JSON.
pub fn frame(op: u32, json: &str) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(8 + json.len());
    bytes.extend_from_slice(&op.to_le_bytes());
    bytes.extend_from_slice(&(json.len() as u32).to_le_bytes());
    bytes.extend_from_slice(json.as_bytes());
    bytes
}

fn write_frame(file: &mut File, op: u32, json: &str) -> std::io::Result<()> {
    file.write_all(&frame(op, json))?;
    file.flush()
}

fn read_frame(file: &mut File) -> std::io::Result<(u32, String)> {
    let mut header = [0u8; 8];
    file.read_exact(&mut header)?;
    let op = u32::from_le_bytes([header[0], header[1], header[2], header[3]]);
    let len = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
    if len > 1 << 20 {
        return Err(std::io::Error::other("frame too large"));
    }
    let mut body = vec![0u8; len];
    file.read_exact(&mut body)?;
    Ok((op, String::from_utf8_lossy(&body).into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn messages_parse() {
        assert_eq!(
            parse("1490548720293642381\n{\"details\":\"Idle\"}"),
            Some(Presence {
                application_id: "1490548720293642381".into(),
                activity: Some("{\"details\":\"Idle\"}".into()),
            })
        );
        assert_eq!(
            parse("1490548720293642381\n").map(|p| p.activity),
            Some(None)
        );
        assert_eq!(parse("not-an-id\n{}"), None);
        assert_eq!(parse("1490548720293642381\nnot json"), None);
        assert_eq!(parse("1490548720293642381"), None);
    }

    #[test]
    fn commands_and_frames_are_shaped_as_discord_reads_them() {
        assert_eq!(
            activity_command(42, Some("{\"details\":\"Idle\"}"), 7),
            "{\"cmd\":\"SET_ACTIVITY\",\"args\":{\"pid\":42,\"activity\":{\"details\":\"Idle\"}},\"nonce\":\"7\"}"
        );
        assert_eq!(
            activity_command(42, None, 8),
            "{\"cmd\":\"SET_ACTIVITY\",\"args\":{\"pid\":42},\"nonce\":\"8\"}"
        );
        assert_eq!(frame(1, "{}"), vec![1, 0, 0, 0, 2, 0, 0, 0, b'{', b'}']);
    }
}
