//! The PS2's online servers, in Studio. They are PS2Online, a program and repository of its own; Studio has its library
//! built in. What that registers (the servers' page and commands) is taken over here into Studio's registries, and what it
//! asks of its window is answered with Studio's. It is on while the PS2 Online pack is enabled.
//!
//! The servers run in a process of their own, `ps2-online`, which a launch starts first when it wants them
//! (`${onlineServer:...}`), and whose control port also has their own traffic, for the Packet Viewer.

use std::{path::PathBuf, rc::Rc};

use gpui_kit::{App, Global};
pub use ps2_online_app::contrib::online::server::RunState;
use ps2_online_app::{
    contrib::online::{self, server},
    platform as theirs,
};

use crate::{
    contrib::{
        console::{self, cdp::Cdp},
        packs,
        releases::Source,
    },
    platform::{
        commands::{self, Command},
        configuration,
        contributions::{self, EditorInput, EditorInstance},
        output,
    },
    workbench::editors,
};

const FEATURE: &str = "ps2-online";
const SERVER: &str = "ps2-online.exe";
const SERVER_PATH: &str = "ps2Online.serverPath";

/// What the servers' settings can look like. The pack's extension.json is PS2Online's own, which has no place for them.
const EXAMPLES: &[(&str, &str)] = &[
    (SERVER_PATH, r#"C:\PS2Online\ps2-online.exe"#),
    ("ps2Online.serverIp", "192.168.1.50"),
    ("ps2Online.bindAddress", "0.0.0.0"),
    ("ps2Online.dnasCertificates", r#"C:\PS2Online\certificates"#),
    ("ps2Online.dnasPackets", r#"C:\PS2Online\dnas"#),
    ("ps2Online.externalDnasServer", "dnas.example.com"),
    ("ps2Online.dataDirectory", r#"C:\PS2Online\data"#),
    ("ps2Online.universeName", "My PS2 Server"),
    (
        "ps2Online.universeDescription",
        "A private server for PS2 games.",
    ),
    ("ps2Online.universeNews", "Welcome! Sign in to play online."),
    ("ps2Online.serverNews", r#"Servers are up.\r\nHave fun!"#),
    ("ps2Online.announcements", r#"["Game night is on Friday."]"#),
    ("ps2Online.eulaText", "Be respectful, and do not cheat."),
    ("ps2Online.applicationName", "SOCOM II"),
    ("ps2Online.allowedAppIds", "[10472]"),
    (
        "ps2Online.briefingRooms",
        r#"[{"name": "ENSIGNS ONLY", "worldId": 64, "maxPlayers": 256, "securityLevel": 0, "genericField": 1048577, "password": ""}]"#,
    ),
    (
        "ps2Online.defaultGames",
        r#"[{"name": "Breach Medley", "maps": [61, 62, 73]}]"#,
    ),
    ("ps2Online.universePatchVersion", "r0004"),
    ("ps2Online.patchFile", r#"C:\PS2Online\patch\APACHE00.ZDB"#),
    (
        "ps2Online.svoPatchFile",
        r#"C:\PS2Online\patch\TRIDENT0.ZDB"#,
    ),
    ("ps2Online.universePatchUrl", "http://192.168.1.50/patch/"),
    (
        "ps2Online.lobbyPokeStreamFile",
        r#"C:\PS2Online\captures\lobby.bin"#,
    ),
    (
        "ps2Online.injections",
        r#"[{"name": "My mod", "file": "C:\\Mods\\mod.bin", "loadAddress": "0x000F0000", "hookAddress": "", "entryPoint": "0x000F0000", "chunkSize": 256}]"#,
    ),
];
/// What launch configurations and console workspaces call the servers.
pub const PS2_ONLINE: &str = "ps2.ps2online";

/// Online servers Studio can run.
pub struct OnlineService {
    pub key: &'static str,
    pub name: &'static str,
}

pub fn is_on(cx: &App) -> bool {
    packs::is_feature_on(cx, FEATURE)
}

/// The online servers of the enabled packs.
pub fn services(cx: &App) -> Vec<OnlineService> {
    let ps2 = OnlineService {
        key: PS2_ONLINE,
        name: "PS2 Online",
    };
    is_on(cx).then_some(ps2).into_iter().collect()
}

/// How the servers `key` names are; none when no enabled pack has them.
pub fn state(cx: &App, key: &str) -> Option<RunState> {
    (key == PS2_ONLINE && is_on(cx)).then(|| server::state(cx))
}

pub fn start(key: &str, cx: &mut App) {
    if key == PS2_ONLINE && is_on(cx) {
        server::start(cx);
    }
}

/// The channel to the servers' control port, kept while they run.
#[derive(Default)]
struct Control(Option<(u16, Cdp)>);
impl Global for Control {}

/// The control channel of the servers `key` names, while they run.
pub fn control(cx: &mut App, key: &str) -> Option<Cdp> {
    let port = server::control_port(cx).filter(|_| key == PS2_ONLINE && is_on(cx))?;
    let kept = &mut cx.default_global::<Control>().0;
    if kept.as_ref().is_none_or(|(p, _)| *p != port) {
        *kept = Some((port, Cdp::local(port)));
    }
    kept.as_ref().map(|(_, c)| c.clone())
}

/// `ps2-online` where the setting says, else beside Ps2Emulator; and the file its settings are written to.
fn program(cx: &App) -> Result<(PathBuf, PathBuf), String> {
    let named = configuration::get_string(cx, SERVER_PATH);
    let program = if named.is_empty() {
        let emulator = configuration::get_string(cx, "ps2Emulator.path");
        PathBuf::from(emulator.as_ref())
            .parent()
            .map(|dir| dir.join(format!("ps2-online{}", std::env::consts::EXE_SUFFIX)))
            .ok_or("Set where ps2-online is in Settings (PS2 Online: Server Path).")?
    } else {
        PathBuf::from(named.as_ref())
    };
    let settings = console::write_section_file(cx, "ps2Online")
        .ok_or("The servers' settings could not be written to the temporary folder.")?;
    Ok((program, settings.into()))
}

fn host() -> theirs::host::Host {
    theirs::host::Host {
        open_editor: |i, pinned, window, cx| {
            let input = EditorInput {
                type_id: i.type_id,
                resource: i.resource,
                title: i.title,
                icon: i.icon,
                description: i.description,
            };
            editors::open_editor(input, pinned, window, cx)
        },
        run_command: commands::execute_with,
        append: |cx, channel, line| output::append(cx, channel, line),
        setting: configuration::get,
        program,
        whose: "Studio's server",
    }
}

pub fn activate(cx: &mut App) {
    packs::register_feature(cx, FEATURE);
    configuration::set_examples(cx, EXAMPLES);
    packs::register_program(
        cx,
        FEATURE,
        packs::Emulator {
            id: FEATURE.into(),
            name: "PS2 Online".into(),
            description:
                "The servers' program, which Studio starts. Their page is built into Studio.".into(),
            programs: vec![SERVER.into()],
            path_setting: Some(SERVER_PATH.into()),
            args: Vec::new(),
            release: Some(Source {
                repo: "FatalityDevelopment/PS2Online".into(),
                asset: None,
            }),
            beside: Some("ps2Emulator.path".into()),
        },
    );
    online::activate_in(host(), cx);
    let made = cx.default_global::<theirs::contributions::Contributions>();
    let types: Vec<_> = made
        .editor_types
        .iter()
        .map(|t| (t.type_id, t.create.clone()))
        .collect();
    for (type_id, create) in types {
        contributions::register_editor_type(cx, type_id, move |i, window, cx| {
            let i = theirs::contributions::EditorInput {
                type_id: i.type_id,
                resource: i.resource.clone(),
                title: i.title.clone(),
                icon: i.icon,
                description: i.description.clone(),
            };
            EditorInstance::new(create(&i, window, cx).view)
        });
    }
    for command in theirs::commands::all(cx) {
        commands::register(
            cx,
            Command {
                id: command.id.clone(),
                title: command.title.clone(),
                category: command.category.clone(),
                run: command.run.clone(),
                enabled: Some(Rc::new({
                    let command = command.clone();
                    move |cx: &App| is_on(cx) && command.is_enabled(cx)
                })),
                hidden: command.hidden,
            },
        );
    }
    // With the pack turned off there is nothing left to stop them with.
    configuration::on_change(cx, |_, cx| {
        if !is_on(cx) && server::is_up(cx) {
            server::stop(cx);
        }
    });
    cx.on_app_quit(|cx| {
        server::stop_and_wait(cx);
        async {}
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use gpui_kit::TestAppContext;
    use serde_json::json;

    use super::*;

    #[test]
    fn the_pack_is_the_extensions_own() {
        let ours = include_str!("../../../../packs/ps2-online/extension.json");
        let theirs = online::settings::EXTENSION;
        assert_eq!(ours.replace('\r', ""), theirs.replace('\r', ""));
    }

    #[gpui_kit::test]
    fn the_servers_go_with_the_pack(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::component::init(cx);
            packs::activate(cx);
            activate(cx);
            let can_start = |cx: &App| {
                commands::get(cx, "online.startServer")
                    .unwrap()
                    .is_enabled(cx)
            };
            assert!(is_on(cx) && can_start(cx));
            assert!(contributions::editor_type(cx, "ps2Online.servers").is_some());
            assert_eq!(services(cx)[0].key, PS2_ONLINE);
            assert_eq!(state(cx, PS2_ONLINE), Some(RunState::Idle));
            assert_eq!(state(cx, "ps2.other"), None);
            assert!(control(cx, PS2_ONLINE).is_none());
            // Beside the emulator, with Studio's settings.
            configuration::set_unsaved(cx, "ps2Emulator.path", json!("C:\\Emu\\ps2.exe"));
            configuration::set_unsaved(cx, "ps2Online.universeName", json!("Mine"));
            let (program, settings) = program(cx).unwrap();
            assert_eq!(program.parent().unwrap().to_str(), Some("C:\\Emu"));
            let settings = std::fs::read_to_string(settings).unwrap();
            assert!(settings.contains("\"universeName\": \"Mine\""));

            configuration::set_unsaved(cx, "console.disabledPacks", json!(["ps2-online"]));
            assert!(!can_start(cx) && services(cx).is_empty());
            assert_eq!(state(cx, PS2_ONLINE), None);
        });
    }
}
