//! Discord presence, as Code Designer's (`web/src/contrib/presence`, `desktop/src/presence.rs`): your Discord status
//! shows the console being debugged ("PlayStation 2"), the game it runs (or Idle), whether Claude is working in the
//! chat, and the game's box cover, by link (the console pack's cover source; Xbox covers through its cover index).
//! Discord is reached over its local pipe (`discord.rs`); Discord can be started before or after Studio.

mod discord;

use std::{
    sync::mpsc::Sender,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use gpui_kit::{App, AsyncApp};
use serde_json::{Map, Value, json};

use crate::platform::configuration::{self, Kind, Section, Setting};

pub const PRESENCE_SETTING: &str = "discord.presence";
pub const APPLICATION_SETTING: &str = "discord.applicationId";
pub const LOGO_SETTING: &str = "discord.showLogo";
/// Code Designer's Discord application: its name is what Discord shows the presence as.
pub const DEFAULT_APPLICATION_ID: &str = "1490548720293642381";
/// The application's own picture (an art asset uploaded to it): shown when there is no box cover, and small beside
/// one with discord.showLogo.
pub const LOGO: &str = "code_designer";
/// How often what is shown is checked against what Studio is doing.
const POLL: Duration = Duration::from_secs(1);

/// What the presence is made from.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PresenceInput {
    /// The console being debugged ("PlayStation 2"); None with no emulator connected.
    pub console: Option<String>,
    /// The emulator's own name ("Ps2Emulator").
    pub emulator: Option<String>,
    /// The game it runs.
    pub game: Option<String>,
    /// An https link to the game's box cover.
    pub cover: Option<String>,
    /// Whether Claude is working in the chat.
    pub ai: bool,
    /// Whether the application's logo shows small beside the cover too (with no cover it is the picture anyway).
    pub logo: bool,
    /// Since when (seconds since 1970) this game, or idling, has been going.
    pub since: u64,
}

/// Discord's activity (its SET_ACTIVITY shape) for `input`.
pub fn presence_activity(input: &PresenceInput) -> Value {
    let details = fit(input.game.as_deref().unwrap_or("Idle"));
    let parts: Vec<&str> = [
        input.console.as_deref(),
        input.ai.then_some("AI is working"),
    ]
    .into_iter()
    .flatten()
    .filter(|p| !p.is_empty())
    .collect();
    let state = if parts.is_empty() {
        "No emulator running".to_owned()
    } else {
        fit(&parts.join(" · "))
    };
    // The game's cover is the picture; with no game, or no cover for it, the logo is.
    let studio = match &input.emulator {
        Some(e) => format!("Code Designer Studio · {e}"),
        None => "Code Designer Studio".to_owned(),
    };
    let mut assets = Map::new();
    match (&input.cover, &input.game) {
        (Some(cover), Some(game)) => {
            assets.insert("large_image".into(), json!(cover));
            let text = match &input.emulator {
                Some(e) => format!("{game} · {e}"),
                None => game.clone(),
            };
            assets.insert("large_text".into(), json!(fit(&text)));
            if input.logo {
                assets.insert("small_image".into(), json!(LOGO));
                assets.insert("small_text".into(), json!(fit(&studio)));
            }
        }
        _ => {
            assets.insert("large_image".into(), json!(LOGO));
            assets.insert("large_text".into(), json!(fit(&studio)));
        }
    }
    json!({
        "details": details,
        "state": state,
        "assets": assets,
        "timestamps": { "start": input.since },
    })
}

/// Discord takes 2 to 128 characters in its text fields.
fn fit(text: &str) -> String {
    let t = text.trim();
    let count = t.chars().count();
    if count > 128 {
        return format!("{}…", t.chars().take(127).collect::<String>());
    }
    if count < 2 {
        return format!("{t}  ").chars().take(2).collect();
    }
    t.to_owned()
}

fn register_settings(cx: &mut App) {
    configuration::register(
        cx,
        Section {
            id: "discord",
            title: "Discord",
            order: 90,
            parent: None,
            settings: vec![
                Setting::new(
                    PRESENCE_SETTING,
                    Kind::Boolean,
                    json!(true),
                    "Discord presence: your Discord status shows the console you are debugging, the game it runs (or Idle), its box cover, and when Claude is working.",
                )
                .common()
                .order(1),
                Setting::new(
                    APPLICATION_SETTING,
                    Kind::String,
                    json!(DEFAULT_APPLICATION_ID),
                    "The Discord application (client) ID the presence is shown as: its name is what Discord shows.",
                )
                .order(2),
                Setting::new(
                    LOGO_SETTING,
                    Kind::Boolean,
                    json!(false),
                    "Show the Code Designer logo small beside the game's box cover in the Discord presence. With no cover the logo is the picture anyway. It is the application's `code_designer` art asset (Discord Developer Portal → Rich Presence → Art Assets).",
                )
                .order(3),
            ],
        },
    );
}

/// The application to show the presence as: the setting's, when it is an application ID.
fn application_id(cx: &App) -> String {
    let id = configuration::get_string(cx, APPLICATION_SETTING)
        .trim()
        .to_owned();
    if (5..=24).contains(&id.len()) && id.bytes().all(|b| b.is_ascii_digit()) {
        id
    } else {
        DEFAULT_APPLICATION_ID.to_owned()
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// What the presence follows between checks.
struct Watch {
    discord: Sender<discord::Presence>,
    since: u64,
    since_key: String,
    last: Option<discord::Presence>,
}

impl Watch {
    fn check(&mut self, cx: &App) {
        let playing = crate::contrib::console::now_playing(cx);
        let key = playing
            .as_ref()
            .map(|p| format!("{}|{}", p.console_id, p.game.as_deref().unwrap_or("")))
            .unwrap_or_default();
        if key != self.since_key {
            self.since_key = key;
            self.since = now();
        }
        let on = configuration::get(cx, PRESENCE_SETTING) != Value::Bool(false);
        let activity = on.then(|| {
            let p = playing.unwrap_or_default();
            presence_activity(&PresenceInput {
                console: (!p.console.is_empty()).then_some(p.console),
                emulator: p.emulator,
                game: p.game,
                cover: p.cover,
                ai: crate::contrib::chat::is_busy(cx),
                logo: configuration::get_bool(cx, LOGO_SETTING),
                since: self.since,
            })
            .to_string()
        });
        let wanted = discord::Presence {
            application_id: application_id(cx),
            activity,
        };
        if self.last.as_ref() == Some(&wanted) {
            return;
        }
        self.last = Some(wanted.clone());
        let _ = self.discord.send(wanted);
    }
}

pub fn activate(cx: &mut App) {
    register_settings(cx);
    let (tx, _thread) = discord::start();
    let mut watch = Watch {
        discord: tx,
        since: now(),
        since_key: String::new(),
        last: None,
    };
    cx.spawn(async move |cx: &mut AsyncApp| {
        loop {
            cx.update(|cx| watch.check(cx));
            cx.background_executor().timer(POLL).await;
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn idles_with_the_logo() {
        let a = presence_activity(&PresenceInput {
            since: 1_700_000_000,
            ..Default::default()
        });
        assert_eq!(a["details"], "Idle");
        assert_eq!(a["state"], "No emulator running");
        assert_eq!(a["assets"]["large_image"], LOGO);
        assert_eq!(a["assets"]["large_text"], "Code Designer Studio");
        assert_eq!(a["timestamps"]["start"], 1_700_000_000);
    }

    #[test]
    fn shows_the_game_and_its_cover_by_link() {
        let cover = "https://raw.githubusercontent.com/MobCat/MobCats-original-xbox-game-list/main/thumbnail/AC/AC00101A.jpg";
        let a = presence_activity(&PresenceInput {
            console: Some("Xbox".into()),
            emulator: Some("XboxEmulator".into()),
            game: Some("Halo".into()),
            cover: Some(cover.into()),
            ai: true,
            logo: true,
            since: 1,
        });
        assert_eq!(a["details"], "Halo");
        assert_eq!(a["state"], "Xbox · AI is working");
        assert_eq!(a["assets"]["large_image"], cover);
        assert_eq!(a["assets"]["large_text"], "Halo · XboxEmulator");
        assert_eq!(a["assets"]["small_image"], LOGO);
        assert_eq!(
            a["assets"]["small_text"],
            "Code Designer Studio · XboxEmulator"
        );
    }

    #[test]
    fn a_game_without_a_cover_shows_the_logo() {
        let a = presence_activity(&PresenceInput {
            console: Some("PlayStation 2".into()),
            game: Some("X".into()),
            logo: true,
            ..Default::default()
        });
        assert_eq!(a["details"], "X ");
        assert_eq!(a["assets"]["large_image"], LOGO);
        assert!(a["assets"].get("small_image").is_none());
    }

    #[test]
    fn fits_discords_text_fields() {
        assert_eq!(fit(&"a".repeat(200)).chars().count(), 128);
        assert_eq!(fit(" Halo "), "Halo");
        assert_eq!(fit(""), "  ");
    }
}
