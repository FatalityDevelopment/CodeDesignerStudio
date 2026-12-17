//! What the dissector knows about a game's online protocol, from its console pack (`contributes.packetProtocols`):
//! a protocol's tables and explanations (the PS2 pack's `knowledge/medius.json`: the server ports, SCE-RT record
//! types, Medius message names and payload layouts, enums, and what each is for) and each game's own messages
//! (`knowledge/socom2.json`: SOCOM II's DME game messages and object classes). Another Medius game adds its own
//! catalog; another protocol adds its own entry (and its decoder here).

use std::{collections::HashMap, sync::Arc};

use gpui_kit::App;
use regex::Regex;
use serde_json::Value;

/// A server's port, as the port map names it.
#[derive(Clone, Debug, PartialEq)]
pub struct ServerPort {
    pub port: u16,
    pub name: String,
    /// Its traffic is SCE-RT records.
    pub scert: bool,
}

/// A field of a Medius or SCERT payload layout.
#[derive(Clone, Debug, PartialEq)]
pub struct PayloadField {
    pub name: String,
    /// uint (little-endian), asciiz (NUL-terminated), bool, bytes.
    pub kind: String,
    pub length: usize,
    pub enumeration: Option<String>,
    pub optional: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct GameField {
    pub name: String,
    pub offset: usize,
    pub kind: String,
    /// A derived value ("len(text)+6"), filled when left empty.
    pub auto: Option<String>,
}

/// One of a game's own messages (DME class 2).
#[derive(Clone, Debug, PartialEq)]
pub struct GameMessage {
    pub id: u8,
    pub name: String,
    pub size: Option<usize>,
    pub description: String,
    pub fields: Vec<GameField>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ObjectField {
    pub name: String,
    pub kind: String,
    pub size: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ObjectClass {
    pub type_id: u8,
    pub name: String,
    pub fields: Vec<ObjectField>,
}

impl ObjectClass {
    pub fn record_size(&self) -> usize {
        self.fields.iter().map(|f| f.size).sum()
    }
}

/// A game's catalog of its own messages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GameCatalog {
    pub name: String,
    pub messages: HashMap<u8, GameMessage>,
    pub object_classes: HashMap<u8, ObjectClass>,
}

#[derive(Clone, Debug)]
pub struct Phase {
    pub id: String,
    pub name: String,
    pub about: String,
}

/// A host name rule: names it matches are explained.
#[derive(Clone, Debug)]
pub struct HostRule {
    pub pattern: Regex,
    pub about: String,
    pub prefix: Vec<(String, String)>,
}

/// One protocol's tables (the Medius family's, for the PS2).
#[derive(Clone, Debug, Default)]
pub struct Protocol {
    pub id: String,
    pub name: String,
    pub ports: Vec<ServerPort>,
    pub phases: Vec<Phase>,
    pub scert_about: String,
    pub scert: HashMap<String, String>,
    pub class_about: HashMap<String, String>,
    pub medius: HashMap<String, String>,
    pub dme_about: HashMap<String, String>,
    pub tls_about: String,
    pub tls_content: HashMap<u8, (String, String)>,
    pub tls_handshake: HashMap<u8, (String, String)>,
    pub ssl2_hello_about: String,
    pub dhcp_types: HashMap<u8, (String, String)>,
    pub hosts: Vec<HostRule>,
    pub rt_msg_type: HashMap<u8, String>,
    pub net_message_class: HashMap<u8, String>,
    pub lobby: HashMap<u8, String>,
    pub lobby_ext: HashMap<u8, String>,
    pub dme: HashMap<u8, String>,
    pub dme_app: HashMap<u8, String>,
    pub enums: HashMap<String, HashMap<i64, String>>,
    pub medius_schemas: HashMap<u32, Vec<PayloadField>>,
    pub scert_schemas: HashMap<u8, Vec<PayloadField>>,
    /// Every game's catalog, merged (games of one protocol do not share message ids with different meanings
    /// within one capture).
    pub game: GameCatalog,
}

fn text(v: &Value, k: &str) -> String {
    v.get(k).and_then(Value::as_str).unwrap_or("").to_owned()
}

fn by_number(v: &Value) -> HashMap<u8, String> {
    v.as_object()
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| Some((k.parse::<u8>().ok()?, v.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

fn named_pairs(v: &Value) -> HashMap<u8, (String, String)> {
    v.as_object()
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| {
                    Some((k.parse::<u8>().ok()?, (text(v, "name"), text(v, "about"))))
                })
                .collect()
        })
        .unwrap_or_default()
}

fn strings(v: &Value) -> HashMap<String, String> {
    v.as_object()
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                .collect()
        })
        .unwrap_or_default()
}

fn layout(v: &Value) -> Vec<PayloadField> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|f| PayloadField {
            name: text(f, "name"),
            kind: text(f, "type"),
            length: f["length"].as_u64().unwrap_or(0) as usize,
            enumeration: Some(text(f, "enum")).filter(|e| !e.is_empty()),
            optional: f["optional"].as_bool().unwrap_or(false),
        })
        .collect()
}

/// A protocol from its tables file (`knowledge/medius.json`).
pub fn protocol_from(v: &Value, name: &str) -> Protocol {
    let e = &v["explain"];
    let t = &v["tables"];
    Protocol {
        id: text(v, "protocol"),
        name: name.to_owned(),
        ports: v["ports"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| {
                Some(ServerPort {
                    port: p["port"].as_u64()? as u16,
                    name: text(p, "name"),
                    scert: p["scert"].as_bool().unwrap_or(false),
                })
            })
            .collect(),
        phases: v["phases"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| Phase {
                id: text(p, "id"),
                name: text(p, "name"),
                about: text(p, "about"),
            })
            .collect(),
        scert_about: text(e, "scertAbout"),
        scert: strings(&e["scert"]),
        class_about: strings(&e["classAbout"]),
        medius: strings(&e["medius"]),
        dme_about: strings(&e["dme"]),
        tls_about: text(e, "tlsAbout"),
        tls_content: named_pairs(&e["tlsContent"]),
        tls_handshake: named_pairs(&e["tlsHandshake"]),
        ssl2_hello_about: text(e, "ssl2HelloAbout"),
        dhcp_types: named_pairs(&e["dhcpTypes"]),
        hosts: e["hosts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|h| {
                Some(HostRule {
                    pattern: Regex::new(&format!("(?i){}", text(h, "pattern"))).ok()?,
                    about: text(h, "about"),
                    prefix: h["prefix"]
                        .as_object()
                        .map(|o| {
                            o.iter()
                                .filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_owned())))
                                .collect()
                        })
                        .unwrap_or_default(),
                })
            })
            .collect(),
        rt_msg_type: by_number(&t["rtMsgType"]),
        net_message_class: by_number(&t["netMessageClass"]),
        lobby: by_number(&t["lobby"]),
        lobby_ext: by_number(&t["lobbyExt"]),
        dme: by_number(&t["dme"]),
        dme_app: by_number(&t["dmeApp"]),
        enums: t["enums"]
            .as_object()
            .map(|o| {
                o.iter()
                    .map(|(name, values)| {
                        let map = values
                            .as_object()
                            .map(|m| {
                                m.iter()
                                    .filter_map(|(k, v)| {
                                        Some((k.parse::<i64>().ok()?, v.as_str()?.to_owned()))
                                    })
                                    .collect()
                            })
                            .unwrap_or_default();
                        (name.clone(), map)
                    })
                    .collect()
            })
            .unwrap_or_default(),
        medius_schemas: t["mediusSchemas"]
            .as_object()
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| Some((k.parse::<u32>().ok()?, layout(v))))
                    .collect()
            })
            .unwrap_or_default(),
        scert_schemas: t["scertSchemas"]
            .as_object()
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| Some((k.parse::<u8>().ok()?, layout(v))))
                    .collect()
            })
            .unwrap_or_default(),
        game: GameCatalog::default(),
    }
}

/// A game's catalog (`knowledge/socom2.json`) added to `into`.
pub fn add_game(into: &mut GameCatalog, v: &Value, name: &str) {
    if into.name.is_empty() {
        into.name = name.to_owned();
    }
    for m in v["messages"].as_array().into_iter().flatten() {
        let Some(id) = m["id"].as_u64() else { continue };
        into.messages.insert(
            id as u8,
            GameMessage {
                id: id as u8,
                name: text(m, "name"),
                size: m["size"].as_u64().map(|s| s as usize),
                description: text(m, "description"),
                fields: m["fields"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|f| GameField {
                        name: text(f, "name"),
                        offset: f["offset"].as_u64().unwrap_or(0) as usize,
                        kind: text(f, "type"),
                        auto: Some(text(f, "auto")).filter(|a| !a.is_empty()),
                    })
                    .collect(),
            },
        );
    }
    for c in v["objectClasses"].as_array().into_iter().flatten() {
        let Some(t) = c["type"].as_u64() else {
            continue;
        };
        into.object_classes.insert(
            t as u8,
            ObjectClass {
                type_id: t as u8,
                name: text(c, "name"),
                fields: c["fields"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|f| ObjectField {
                        name: text(f, "name"),
                        kind: text(f, "type"),
                        size: f["size"].as_u64().unwrap_or(0) as usize,
                    })
                    .collect(),
            },
        );
    }
}

impl Protocol {
    pub fn phase(&self, id: &str) -> Option<&Phase> {
        self.phases.iter().find(|p| p.id == id)
    }

    /// What a SCERT record type is for (by its RT_MSG_ name).
    pub fn scert_explained(&self, name: &str) -> Option<&String> {
        self.scert.get(name.trim_start_matches("RT_MSG_"))
    }

    /// What a Medius (or MGCL) message is for, by its name; names not listed get a reading of the name itself.
    pub fn medius_explained(&self, name: &str) -> Option<String> {
        let base = name.trim_end_matches(['0', '1']);
        if let Some(a) = self.medius.get(base) {
            return Some(a.clone());
        }
        if let Some(request) = base
            .strip_suffix("Response")
            .map(|r| r.trim_end_matches('_').trim_end_matches("Request"))
            .filter(|r| !r.is_empty())
        {
            let asked = self
                .medius
                .get(request)
                .or_else(|| self.medius.get(&format!("{request}Request")));
            return Some(match asked {
                Some(a) => format!("The server's answer to {request}. ({a})"),
                None => format!("The server's answer to {request}."),
            });
        }
        let has = |s: &str| base.contains(s);
        if base.starts_with("Server") {
            return Some(
                "MGCL: a message between a game (DME) server and the lobby, not from a player."
                    .into(),
            );
        }
        if base.starts_with("Util") {
            return Some("A server-side utility message (between Medius servers).".into());
        }
        if base.starts_with("File") {
            return Some(
                "The Medius file service: files stored for the game on the server.".into(),
            );
        }
        if base.starts_with("Billing") || base.starts_with("PurchaseProduct") {
            return Some("The Medius billing service (subscriptions and purchases).".into());
        }
        if has("Clan") {
            return Some(
                "The clan system: clans, members, invitations, messages and team challenges."
                    .into(),
            );
        }
        if has("Buddy") || has("Ignore") {
            return Some("The buddy system: friends and ignored players.".into());
        }
        if has("Ladder") || has("Stats") || has("Rank") {
            return Some("Stats and ladders: the rankings the game keeps on the server.".into());
        }
        if has("Token") {
            return Some("Tokens: locks on shared game objects.".into());
        }
        None
    }

    /// What a host in a DNS lookup is.
    pub fn host_explained(&self, name: &str) -> Option<String> {
        let n = name.to_lowercase();
        let rule = self.hosts.iter().find(|h| h.pattern.is_match(&n))?;
        Some(
            rule.prefix
                .iter()
                .find(|(p, _)| n.starts_with(p.as_str()))
                .map(|(_, a)| a.clone())
                .unwrap_or_else(|| rule.about.clone()),
        )
    }
}

/// Every enabled pack's protocols, with their games' catalogs.
#[derive(Clone, Debug, Default)]
pub struct Knowledge {
    pub protocols: Vec<Protocol>,
}

impl Knowledge {
    /// The protocol a server port belongs to, and the port's entry.
    pub fn server(&self, port: u16) -> Option<(&Protocol, &ServerPort)> {
        self.protocols
            .iter()
            .find_map(|p| p.ports.iter().find(|s| s.port == port).map(|s| (p, s)))
    }

    /// The first protocol (its explanations of the generic layers: TLS for DNAS, DHCP, hosts).
    pub fn primary(&self) -> Option<&Protocol> {
        self.protocols.first()
    }

    pub fn all_ports(&self) -> Vec<u16> {
        self.protocols
            .iter()
            .flat_map(|p| p.ports.iter().map(|s| s.port))
            .collect()
    }
}

/// The knowledge from a pack manifest and a reader of its files.
pub fn from_manifest(manifest: &Value, read: &dyn Fn(&str) -> Option<Vec<u8>>) -> Vec<Protocol> {
    let json = |file: &str| -> Option<Value> { serde_json::from_slice(&read(file)?).ok() };
    manifest["contributes"]["packetProtocols"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let mut protocol = protocol_from(&json(p["tables"].as_str()?)?, &text(p, "name"));
            if protocol.id.is_empty() {
                protocol.id = text(p, "id");
            }
            for g in p["games"].as_array().into_iter().flatten() {
                if let Some(catalog) = g["catalog"].as_str().and_then(json) {
                    add_game(&mut protocol.game, &catalog, &text(g, "name"));
                }
            }
            Some(protocol)
        })
        .collect()
}

/// The knowledge of every enabled pack, read once (again when the enabled packs change).
pub fn knowledge(cx: &App) -> Arc<Knowledge> {
    static CACHE: std::sync::Mutex<Option<(Vec<String>, Arc<Knowledge>)>> =
        std::sync::Mutex::new(None);
    let packs = crate::contrib::packs::active(cx);
    let ids: Vec<String> = packs.iter().map(|p| p.id.clone()).collect();
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((cached, k)) = cache.as_ref()
        && *cached == ids
    {
        return k.clone();
    }
    let protocols = packs
        .iter()
        .flat_map(|p| from_manifest(&p.manifest, &|f| crate::contrib::packs::read_file(p, f)))
        .collect();
    let k = Arc::new(Knowledge { protocols });
    *cache = Some((ids, k.clone()));
    k
}
#[cfg(test)]
pub fn ps2_knowledge() -> Knowledge {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../packs/ps2");
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(root.join("console.json")).unwrap()).unwrap();
    Knowledge {
        protocols: from_manifest(&manifest, &|f| std::fs::read(root.join(f)).ok()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_ps2_packs_medius_tables_and_socom_catalog() {
        let k = ps2_knowledge();
        assert_eq!(k.protocols.len(), 1);
        let p = &k.protocols[0];
        assert_eq!(p.id, "medius");
        assert_eq!(k.server(10075).map(|(_, s)| s.name.as_str()), Some("MLS"));
        assert!(k.server(10075).unwrap().1.scert);
        assert_eq!(p.rt_msg_type.len(), 57);
        assert!(p.medius_schemas.contains_key(&768));
        assert_eq!(p.game.messages.len(), 26);
        assert_eq!(p.game.object_classes.len(), 7);
        // Listed names are explained as listed; an unlisted answer reads as the answer to its request.
        let explained = |name: &str| p.medius_explained(name).unwrap_or_default();
        assert!(explained("AccountLoginResponse").starts_with("Whether the login worked"));
        assert!(
            explained("GetMyClansResponse").starts_with("The server's answer to GetMyClans. (")
        );
        assert!(explained("ClanInvitationsXYZ").starts_with("The clan system"));
        assert!(
            p.host_explained("gate1.us.dnas.playstation.org")
                .unwrap()
                .starts_with("The DNAS gateway")
        );
        assert_eq!(p.host_explained("example.com"), None);
    }
}
