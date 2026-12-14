//! PS2 Online (`web/src/contrib/online/online.tsx`): the settings of the online servers Ps2Emulator runs inside
//! itself (`--online`). Studio writes the section to a file at launch (`${settingsFile:ps2Online:...}` in the PS2
//! pack's launch arguments) and passes it with `--online-settings`. The retail rooms and games the defaults hold
//! are `web/src/contrib/online/retail.ts`, exported to `assets/online-retail.json`.

use gpui_kit::App;
use serde_json::{Value, json};

use crate::platform::configuration::{self, Kind, Section, Setting};

const RETAIL: &str = include_str!("../../assets/online-retail.json");

pub fn activate(cx: &mut App) {
    let retail: Value = serde_json::from_str(RETAIL).unwrap_or_default();
    let text = |key, order, default: &str, description| {
        Setting::new(key, Kind::String, json!(default), description).order(order)
    };
    let choice = |key, values: &[&'static str], default: &str, order, description| {
        Setting::new(
            key,
            Kind::Enum(values.iter().map(|v| (*v, None)).collect()),
            json!(default),
            description,
        )
        .order(order)
    };
    let check = |key, default: bool, order, description| {
        Setting::new(key, Kind::Boolean, json!(default), description).order(order)
    };
    let list = |key, default: Value, order, description| {
        Setting::new(key, Kind::Json, default, description).order(order)
    };
    configuration::register(
        cx,
        Section {
            id: "ps2Online",
            title: "PS2 Online",
            order: 16,
            settings: vec![
                text("ps2Online.dnasCertificates", 1, "", "The folder with the DNAS gateway's TLS certificates: cert-us.pem / cert-eu.pem / cert-jp.pem, each with its -key.pem, and ca-cert.pem (Code Designer's multiplayer server keeps them in CodeDesigner.Ps2.Multiplayer\\Certificates). Without them DNAS does not start."),
                text("ps2Online.dnasPackets", 2, "", "The captured DNAS packets each game's signed ticket is taken from, laid out as <region>/packets/<lookup>_<operation> (Code Designer's CodeDesigner.Ps2.Multiplayer\\Data). A game whose ticket is not cached or captured fails DNAS."),
                choice("ps2Online.dnasRegion", &["us-gw", "eu-gw", "gai-gw"], "us-gw", 3, "Which certificate DNAS presents (us-gw: cert-us, eu-gw: cert-eu, gai-gw: cert-jp), and the packet region searched first for a ticket."),
                text("ps2Online.externalDnasServer", 4, "", "Send DNAS to another server (an IP address or host name) instead of running it here. Empty: DNAS runs inside the emulator."),
                text("ps2Online.dataDirectory", 5, "", "Where accounts, clans, stats and DNAS tickets are kept (server-data.json, bans.json, dnas/RSA). Code Designer's multiplayer server kept its own next to its program (bin\\Debug\\net8.0\\Data): copy its server-data.json in and its accounts carry over. Empty: %LOCALAPPDATA%\\Ps2Emulator\\online."),
                choice("ps2Online.logLevel", &["debug", "info", "warning", "error"], "info", 6, "How much the PS2 Online output channel shows: debug adds every message's bytes."),
                text("ps2Online.universeName", 10, "", "The universe's name on the game's universe screen. Empty: Ps2Emulator."),
                text("ps2Online.universeDescription", 11, "", "The universe's description beside its name."),
                text("ps2Online.universeNews", 12, "", "News shown at universe select, before logging in."),
                text("ps2Online.serverNews", 13, "", "The lobby's SERVER NEWS panel, after logging in. \\r\\n breaks a line."),
                list("ps2Online.announcements", json!([]), 14, "More news items, each its own entry after the server news."),
                text("ps2Online.eulaText", 15, "", "The usage policy players agree to on entering the lobby."),
                text("ps2Online.applicationName", 16, "SOCOM II", "The game's name in find-player and room searches."),
                check("ps2Online.autoCreateAccounts", true, 20, "Create an account the first time a name logs in. Off: only registered accounts log in."),
                list("ps2Online.allowedAppIds", json!([]), 21, "The AppIds allowed to connect (SOCOM II NTSC-U reports 10472); empty accepts any. A console refused is logged with its AppId."),
                list("ps2Online.briefingRooms", retail["rooms"].clone(), 22, "The BRIEFING screen's rooms (the default is the 11 retail rooms). Rank / order: byte 0 is a rank mask (1 Ensign, 2 Lieutenant, 4 Lt Commander, 8 Captain; 0 open to all), byte 3 the display order."),
                choice("ps2Online.briefingRoomSortOrder", &["Manual", "Alphabetical"], "Manual", 23, "The rooms in the order written, or by name."),
                list("ps2Online.defaultGames", retail["games"].clone(), 24, "The permanent games listed in every room: [{\"name\", \"maps\": [map IDs in rotation order]}]. The default is the 27 retail ones."),
                check("ps2Online.communityRetailReplies", false, 25, "Answer the community connection's VersionServer, SetGameListFilter and PlayerInfo as the retail server did (rooms always get them)."),
                check("ps2Online.dmePlayerNotifications", false, 26, "Tell a game's players when others join or leave (SERVER_CONNECT_NOTIFY). Not yet confirmed on hardware."),
                text("ps2Online.universePatchVersion", 30, "r0004", "The patch level announced to consoles; one at another level downloads APACHE00.ZDB. Empty: no patch check."),
                text("ps2Online.patchFile", 31, "", "The APACHE00.ZDB unpatched consoles download. Empty: <data folder>\\patch\\APACHE00.ZDB."),
                Setting::new(
                    "ps2Online.universePatchUrl",
                    Kind::String,
                    retail["patchUrl"].clone(),
                    "The http:// folder URL consoles download APACHE00.ZDB from (it ends in /). The default is the emulator's own patch server behind its network gateway (192.0.2.1); empty means the same.",
                )
                .order(32),
                text("ps2Online.lobbyPokeStreamFile", 33, "", "A captured SERVER_MEMORY_POKE stream (the retail online-code download) replayed to each console that reaches the lobby."),
                list("ps2Online.injections", json!([]), 34, "Binaries pushed into the console at the lobby: [{\"name\", \"file\", \"loadAddress\", \"hookAddress\", \"entryPoint\", \"chunkSize\"}]."),
                check("ps2Online.debugApiEnabled", true, 40, "Serve the debug API on 127.0.0.1 for the Debug page's scripts: lobby clients and their memory, briefing rooms, virtual players, lobby chat and fake game clients, as Code Designer's multiplayer server served them (Mods\\SOCOM2\\bots\\socom_bots.py, Mods\\server\\socom_server.py).")
                    .common(),
                Setting::new(
                    "ps2Online.debugApiPort",
                    Kind::Number {
                        min: Some(1.),
                        max: Some(65535.),
                        integer: true,
                    },
                    json!(10090),
                    "The debug API's port. The scripts call 10090 (or what this is set to, when Studio's settings are on the same machine).",
                )
                .order(41),
            ],
        },
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_retail_defaults_load() {
        let retail: Value = serde_json::from_str(RETAIL).unwrap();
        assert_eq!(retail["rooms"].as_array().unwrap().len(), 11);
        assert_eq!(retail["games"].as_array().unwrap().len(), 27);
        assert!(retail["patchUrl"].as_str().unwrap().starts_with("http://"));
    }
}
