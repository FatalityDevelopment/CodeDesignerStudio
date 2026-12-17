//! What the Packet Viewer's composer builds packets from (`web/src/contrib/network/compose.ts`): every message the
//! dissector knows from the console pack (SCERT records, Medius Lobby / LobbyExt / MGCL messages, DME messages and the
//! game's own messages), each with its fields, encoded the way Code Designer's MessageCatalog.cs encodes them; and
//! editing a captured frame to carry one, with the IPv4, TCP and UDP lengths and checksums made right again
//! (FrameBuilder.cs).

use super::{
    dissect::{hx, medius_type_name},
    knowledge::{PayloadField, Protocol as Tables},
    rc4,
};

/// A field of a message: uint, int, bool, f32, vec3, string (fixed, NUL-padded), bytes (fixed), cstr or hex (the
/// rest).
#[derive(Clone, Debug, PartialEq)]
pub struct CatalogField {
    pub name: String,
    pub kind: String,
    pub offset: usize,
    pub length: usize,
    /// Named values ("MediusSuccess (0)").
    pub options: Vec<String>,
    /// A derived value ("len(text)+6"), filled when left empty.
    pub auto: Option<String>,
    pub optional: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Game,
    Dme,
    Lobby,
    LobbyExt,
    Mgcl,
    Scert,
}

pub const KINDS: [(Kind, &str); 6] = [
    (Kind::Game, "Game"),
    (Kind::Dme, "DME"),
    (Kind::Lobby, "Lobby"),
    (Kind::LobbyExt, "LobbyExt"),
    (Kind::Mgcl, "MGCL"),
    (Kind::Scert, "SCERT"),
];

#[derive(Clone, Debug, PartialEq)]
pub struct CatalogEntry {
    pub kind: Kind,
    /// The app message class byte (unused for SCERT).
    pub cls: u8,
    pub id: u8,
    pub name: String,
    pub description: String,
    /// A fixed size, when the message has one.
    pub size: Option<usize>,
    pub fields: Vec<CatalogField>,
}

/// SCERT records that carry an app message: the composer's wrapper choices.
pub const APP_RECORDS: [(u8, &str); 6] = [
    (0x0b, "CLIENT_APP_TOSERVER"),
    (0x0a, "SERVER_APP"),
    (0x02, "CLIENT_APP_BROADCAST"),
    (0x03, "CLIENT_APP_SINGLE"),
    (0x04, "CLIENT_APP_LIST"),
    (0x0c, "UDP_APP"),
];

fn from_schema(t: &Tables, schema: Option<&Vec<PayloadField>>) -> Vec<CatalogField> {
    let mut off = 0;
    schema
        .into_iter()
        .flatten()
        .map(|f| {
            let mut options: Vec<(i64, String)> = f
                .enumeration
                .as_ref()
                .and_then(|e| t.enums.get(e))
                .map(|values| {
                    values
                        .iter()
                        .map(|(v, n)| {
                            let shown = if *v > 0x7fff_ffff { v - (1 << 32) } else { *v };
                            (shown, format!("{n} ({shown})"))
                        })
                        .collect()
                })
                .unwrap_or_default();
            options.sort_by_key(|(v, _)| *v);
            let field = CatalogField {
                name: f.name.clone(),
                kind: if f.kind == "asciiz" {
                    "string".into()
                } else {
                    f.kind.clone()
                },
                offset: off,
                length: f.length,
                options: options.into_iter().map(|(_, o)| o).collect(),
                auto: None,
                optional: f.optional,
            };
            off += f.length;
            field
        })
        .collect()
}

fn game_kind(t: &str) -> String {
    match t {
        "u8" | "u16" | "u32" => "uint".into(),
        "s8" | "s16" | "s32" => "int".into(),
        _ if t.starts_with("str:") => "string".into(),
        _ => t.into(),
    }
}

fn game_width(t: &str) -> usize {
    match t {
        "u8" | "s8" => 1,
        "u16" | "s16" => 2,
        "u32" | "s32" | "f32" => 4,
        "vec3" => 12,
        _ => t
            .strip_prefix("str:")
            .and_then(|n| n.parse().ok())
            .unwrap_or(0),
    }
}

fn field(name: &str, kind: &str, offset: usize, length: usize) -> CatalogField {
    CatalogField {
        name: name.into(),
        kind: kind.into(),
        offset,
        length,
        options: Vec::new(),
        auto: None,
        optional: false,
    }
}

fn dme_fields(id: u8) -> Vec<CatalogField> {
    match id {
        0x00 => vec![field("Version", "string", 0, 16)],
        0x01 => vec![
            field("Time Of Send", "uint", 0, 4),
            field("Ping Instance", "uint", 4, 1),
            field("Request Echo", "bool", 5, 1),
            field("Padding", "bytes", 6, 2),
        ],
        0x03 => vec![
            field("Class", "uint", 0, 1),
            field("Field Count", "uint", 1, 1),
            field("Object Id", "uint", 2, 2),
        ],
        0x04 => vec![
            field("Owner", "uint", 0, 1),
            field("Class", "uint", 1, 1),
            field("Reserved", "bytes", 2, 2),
            field("Two", "uint", 4, 4),
            field("Object Id", "uint", 8, 4),
            field("Stamp", "uint", 12, 4),
            field("Zero", "uint", 16, 4),
            field("Object Name", "string", 20, 16),
        ],
        0x0a => vec![field("Object Id", "uint", 0, 2)],
        _ => Vec::new(),
    }
}

fn sorted_ids(table: &std::collections::HashMap<u8, String>) -> Vec<u8> {
    let mut ids: Vec<u8> = table.keys().copied().collect();
    ids.sort();
    ids
}

/// Every message the composer can build, from one protocol's tables.
pub fn catalog(t: &Tables) -> Vec<CatalogEntry> {
    let mut list = Vec::new();
    for id in sorted_ids(&t.rt_msg_type) {
        let name = t.rt_msg_type[&id].clone();
        list.push(CatalogEntry {
            kind: Kind::Scert,
            cls: 0,
            id,
            description: t.scert_explained(&name).cloned().unwrap_or_default(),
            name,
            size: None,
            fields: from_schema(t, t.scert_schemas.get(&id)),
        });
    }
    for (kind, cls, table) in [
        (Kind::Lobby, 1u8, &t.lobby),
        (Kind::LobbyExt, 4, &t.lobby_ext),
        (Kind::Mgcl, 0, &t.dme),
    ] {
        for id in sorted_ids(table) {
            let name = medius_type_name(t, cls, id);
            list.push(CatalogEntry {
                kind,
                cls,
                id,
                description: t.medius_explained(&name).unwrap_or_default(),
                name,
                size: None,
                fields: from_schema(t, t.medius_schemas.get(&((id as u32) << 8 | cls as u32))),
            });
        }
    }
    for (id, name) in [
        (0x00u8, "ServerVersion"),
        (0x01, "Ping"),
        (0x03, "ObjectUpdate"),
        (0x04, "ObjectCreate"),
        (0x05, "EndOfBatch"),
        (0x0a, "ObjectDestroy"),
    ] {
        let note = match id {
            0x03 => {
                "Then Field Count × [field index:1][value] in Payload (sizes from the object class)."
            }
            0x04 => "Then every field of the class in index order in Payload.",
            _ => "",
        };
        let description = [
            t.dme_about.get(name).cloned().unwrap_or_default(),
            note.to_owned(),
        ]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ");
        list.push(CatalogEntry {
            kind: Kind::Dme,
            cls: 0,
            id,
            name: name.into(),
            description,
            size: None,
            fields: dme_fields(id),
        });
    }
    let mut game: Vec<_> = t.game.messages.values().collect();
    game.sort_by_key(|m| m.id);
    for m in game {
        list.push(CatalogEntry {
            kind: Kind::Game,
            cls: 2,
            id: m.id,
            name: m.name.clone(),
            description: m.description.clone(),
            size: m.size,
            fields: m
                .fields
                .iter()
                .map(|f| CatalogField {
                    name: f.name.clone(),
                    kind: game_kind(&f.kind),
                    offset: f.offset,
                    length: game_width(&f.kind),
                    options: Vec::new(),
                    auto: f.auto.clone(),
                    optional: false,
                })
                .collect(),
        });
    }
    list
}

// ── Encoding ─────────────────────────────────────────────────────────────────

/// Bytes typed as hex (spaces, commas and 0x prefixes allowed).
pub fn parse_hex(text: &str) -> Result<Vec<u8>, String> {
    let clean: String = text
        .split(|c: char| c.is_whitespace() || c == ',')
        .filter(|p| !p.is_empty())
        .map(|p| {
            p.strip_prefix("0x")
                .or_else(|| p.strip_prefix("0X"))
                .unwrap_or(p)
        })
        .collect();
    if !clean.len().is_multiple_of(2) || !clean.chars().all(|c| c.is_ascii_hexdigit()) {
        let shown: String = text.trim().chars().take(40).collect();
        return Err(format!("\"{shown}\" is not hex bytes."));
    }
    (0..clean.len() / 2)
        .map(|i| u8::from_str_radix(&clean[i * 2..i * 2 + 2], 16).map_err(|e| e.to_string()))
        .collect()
}

/// A whole number typed as decimal or 0x hex, negative allowed.
pub fn parse_integer(text: &str) -> Result<i128, String> {
    let t = text.trim();
    let (neg, body) = t.strip_prefix('-').map(|b| (true, b)).unwrap_or((false, t));
    let v = match body.strip_prefix("0x").or_else(|| body.strip_prefix("0X")) {
        Some(h) if !h.is_empty() && h.chars().all(|c| c.is_ascii_hexdigit()) => {
            i128::from_str_radix(h, 16).ok()
        }
        None if !body.is_empty() && body.chars().all(|c| c.is_ascii_digit()) => body.parse().ok(),
        _ => None,
    }
    .ok_or_else(|| format!("\"{t}\" is not a number."))?;
    Ok(if neg { -v } else { v })
}

fn latin1(text: &str) -> Vec<u8> {
    text.chars().map(|c| (c as u32 & 0xff) as u8).collect()
}

fn unquote(s: &str) -> &str {
    if s.len() >= 2 && s.starts_with('"') && s.ends_with('"') {
        &s[1..s.len() - 1]
    } else {
        s
    }
}

fn le(v: i128, width: usize) -> Vec<u8> {
    (0..width).map(|i| ((v >> (8 * i)) & 0xff) as u8).collect()
}

fn encode_value(f: &CatalogField, raw: &str) -> Result<Vec<u8>, String> {
    let mut v = raw.trim().to_owned();
    match f.kind.as_str() {
        "bool" => {
            let n = match v.to_lowercase().as_str() {
                "true" | "yes" => 1,
                "false" | "no" => 0,
                _ => parse_integer(&v)?,
            };
            Ok(le(n, f.length))
        }
        "uint" | "int" => {
            // An option's name or its "Name (value)" text means its value.
            if let Some(hit) = f.options.iter().find(|o| {
                **o == v || o.starts_with(&format!("{v} (")) || o.ends_with(&format!("({v})"))
            }) && let Some(open) = hit.rfind('(')
            {
                v = hit[open + 1..hit.len() - 1].to_owned();
            }
            Ok(le(parse_integer(&v)?, f.length))
        }
        "string" => {
            let mut out = vec![0u8; f.length];
            let text = latin1(unquote(&v));
            let n = text.len().min(f.length.saturating_sub(1));
            out[..n].copy_from_slice(&text[..n]);
            Ok(out)
        }
        "cstr" => {
            let mut out = latin1(unquote(&v));
            out.push(0);
            Ok(out)
        }
        "hex" => parse_hex(&v),
        "bytes" => Ok(parse_hex(&v).unwrap_or_else(|_| latin1(&v))),
        "f32" | "vec3" => {
            let mut out = vec![0u8; f.length];
            for (i, part) in v
                .replace(['(', ')'], "")
                .split(',')
                .take(f.length / 4)
                .enumerate()
            {
                let n: f32 = part
                    .trim()
                    .parse()
                    .map_err(|_| format!("\"{v}\" is not a number."))?;
                out[i * 4..i * 4 + 4].copy_from_slice(&n.to_le_bytes());
            }
            Ok(out)
        }
        _ => parse_hex(&v),
    }
}

fn is_tail(kind: &str) -> bool {
    kind == "cstr" || kind == "hex"
}

/// One message encoded: [class][id][body] for app messages, the record body for SCERT. Fields left empty are zero;
/// `Payload` (hex) goes after the fields, which is how a message without a layout gets a body.
pub fn encode_message(
    entry: &CatalogEntry,
    values: &std::collections::HashMap<String, String>,
) -> Result<Vec<u8>, String> {
    let given = |name: &str| values.get(name).is_some_and(|v| !v.trim().is_empty());
    let fixed_end = entry
        .fields
        .iter()
        .filter(|f| !is_tail(&f.kind) && (!f.optional || given(&f.name)))
        .map(|f| f.offset + f.length)
        .max()
        .unwrap_or(0);
    let mut body = vec![0u8; entry.size.unwrap_or(0).max(fixed_end)];
    let mut tail = Vec::new();
    let mut tail_at = body.len();
    for f in &entry.fields {
        if !given(&f.name) {
            continue;
        }
        let enc = encode_value(f, &values[&f.name]).map_err(|e| format!("{}: {e}", f.name))?;
        if is_tail(&f.kind) {
            tail_at = tail_at.min(f.offset);
            tail = enc;
            continue;
        }
        let n = enc
            .len()
            .min(f.length)
            .min(body.len().saturating_sub(f.offset));
        body[f.offset..f.offset + n].copy_from_slice(&enc[..n]);
    }
    body.truncate(tail_at.min(body.len()));
    body.extend(tail);
    // Derived fields (a chat message's size = len(text) + 6), unless typed.
    for f in &entry.fields {
        let Some(auto) = f.auto.as_deref().map(str::trim) else {
            continue;
        };
        if given(&f.name) {
            continue;
        }
        let Some((source, add)) = auto
            .strip_prefix("len(")
            .and_then(|r| r.split_once(')'))
            .and_then(|(s, rest)| {
                Some((
                    s.trim(),
                    rest.trim()
                        .strip_prefix('+')?
                        .trim()
                        .parse::<usize>()
                        .ok()?,
                ))
            })
        else {
            continue;
        };
        let size = latin1(values.get(source).map(String::as_str).unwrap_or("")).len() + add;
        if f.offset + f.length > body.len() {
            body.resize(f.offset + f.length, 0);
        }
        body[f.offset..f.offset + f.length].copy_from_slice(&le(size as i128, f.length));
        // The game sends exactly `size` bytes.
        if f.name == "size" && body.len() < size {
            body.resize(size, 0);
        }
    }
    if given("Payload") {
        body.extend(parse_hex(&values["Payload"])?);
    }
    Ok(if entry.kind == Kind::Scert {
        body
    } else {
        let mut out = vec![entry.cls, entry.id];
        out.extend(body);
        out
    })
}

/// A SCERT record around an app message (or a SCERT body): [type][length:u16 LE][target prefix][payload]. `target`
/// fills APP_SINGLE's u16 and APP_LIST's one-entry list. With a key the record is RC4-encrypted:
/// [type | 0x80][length][hash:4][ciphertext].
pub fn wrap_scert(
    kind: u8,
    payload: &[u8],
    target: u16,
    key: Option<&[u8]>,
    context: u8,
) -> Result<Vec<u8>, String> {
    let mut plain = match kind {
        0x03 | 0x33 => target.to_le_bytes().to_vec(),
        0x04 | 0x34 => {
            let mut p = vec![1];
            p.extend(target.to_le_bytes());
            p
        }
        _ => Vec::new(),
    };
    plain.extend_from_slice(payload);
    if plain.len() > 0xffff {
        return Err("A SCERT record holds at most 65535 bytes.".into());
    }
    let len = (plain.len() as u16).to_le_bytes();
    Ok(match key {
        None => [vec![kind], len.to_vec(), plain].concat(),
        Some(key) => {
            let (cipher, hash) = rc4::encrypt(key, context, &plain);
            [vec![kind | 0x80], len.to_vec(), hash.to_vec(), cipher].concat()
        }
    })
}

// ── Frames ───────────────────────────────────────────────────────────────────

/// Where a frame's TCP or UDP payload is: (protocol, offset, length); None for anything but IPv4 TCP/UDP.
pub fn locate_payload(frame: &[u8]) -> Option<(u8, usize, usize)> {
    if frame.len() < 34 || frame[12] != 0x08 || frame[13] != 0x00 {
        return None;
    }
    let ihl = (frame[14] & 0x0f) as usize * 4;
    let protocol = frame[23];
    let l4 = 14 + ihl;
    let ip_end = (14 + ((frame[16] as usize) << 8 | frame[17] as usize)).min(frame.len());
    let offset = match protocol {
        6 if frame.len() >= l4 + 20 => l4 + (frame[l4 + 12] >> 4) as usize * 4,
        17 if frame.len() >= l4 + 8 => l4 + 8,
        _ => return None,
    };
    (offset <= frame.len()).then(|| (protocol, offset, ip_end.saturating_sub(offset)))
}

/// A copy of the frame with its TCP/UDP payload replaced and its lengths and checksums made right.
pub fn replace_payload(frame: &[u8], payload: &[u8]) -> Result<Vec<u8>, String> {
    let (_, offset, _) = locate_payload(frame)
        .ok_or("This frame is not IPv4 TCP or UDP, so it has no payload to replace.")?;
    let mut out = frame[..offset].to_vec();
    out.extend_from_slice(payload);
    let n = out.len() - 14;
    set_ip_length(&mut out, n);
    fix_checksums(&mut out);
    Ok(out)
}

/// Lengths and checksums made right after a hand edit. The IPv4 length follows the frame's, except for a minimum-size
/// (60-byte) frame whose shorter length is Ethernet padding.
pub fn fix_frame(mut frame: Vec<u8>) -> Vec<u8> {
    if frame.len() < 34 || frame[12] != 0x08 || frame[13] != 0x00 {
        return frame;
    }
    let old_total = (frame[16] as usize) << 8 | frame[17] as usize;
    if !(frame.len() == 60 && old_total < 46) {
        let n = frame.len() - 14;
        set_ip_length(&mut frame, n);
    }
    fix_checksums(&mut frame);
    frame
}

fn set_ip_length(frame: &mut [u8], length: usize) {
    let v = length.min(0xffff) as u16;
    frame[16..18].copy_from_slice(&v.to_be_bytes());
}

fn sum16(data: &[u8], start: usize, end: usize) -> u32 {
    let mut sum = 0u32;
    let mut i = start;
    while i + 1 < end {
        sum += (data[i] as u32) << 8 | data[i + 1] as u32;
        i += 2;
    }
    if i < end {
        sum += (data[i] as u32) << 8;
    }
    sum
}

fn fold(mut sum: u32) -> u16 {
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

fn fix_checksums(frame: &mut [u8]) {
    let ihl = (frame[14] & 0x0f) as usize * 4;
    if frame.len() < 14 + ihl {
        return;
    }
    frame[24] = 0;
    frame[25] = 0;
    let ip_sum = fold(sum16(frame, 14, 14 + ihl));
    frame[24..26].copy_from_slice(&ip_sum.to_be_bytes());
    let Some((protocol, _, _)) = locate_payload(frame) else {
        return;
    };
    let l4 = 14 + ihl;
    let total = (frame[16] as usize) << 8 | frame[17] as usize;
    let l4_len = total.saturating_sub(ihl).min(frame.len() - l4);
    if l4_len == 0 {
        return;
    }
    // Pseudo-header: source, destination, protocol, length.
    let pseudo = sum16(frame, 26, 34) + protocol as u32 + l4_len as u32;
    if protocol == 17 {
        frame[l4 + 4..l4 + 6].copy_from_slice(&(l4_len as u16).to_be_bytes());
        frame[l4 + 6] = 0;
        frame[l4 + 7] = 0;
        let c = match fold(pseudo + sum16(frame, l4, l4 + l4_len)) {
            0 => 0xffff,
            c => c,
        };
        frame[l4 + 6..l4 + 8].copy_from_slice(&c.to_be_bytes());
    } else if l4_len >= 20 {
        frame[l4 + 16] = 0;
        frame[l4 + 17] = 0;
        let c = fold(pseudo + sum16(frame, l4, l4 + l4_len));
        frame[l4 + 16..l4 + 18].copy_from_slice(&c.to_be_bytes());
    }
}

/// Bytes as the composer shows them: 16 to a line.
pub fn to_hex(b: &[u8]) -> String {
    b.chunks(16)
        .map(|c| {
            c.iter()
                .map(|x| hx(*x as u64, 2))
                .collect::<Vec<_>>()
                .join(" ")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::{super::knowledge::ps2_knowledge, *};
    use std::collections::HashMap;

    #[test]
    fn builds_a_medius_message_into_a_frame_that_dissects() {
        let k = ps2_knowledge();
        let t = &k.protocols[0];
        let list = catalog(t);
        assert!(list.iter().any(|e| e.kind == Kind::Game));
        let login = list
            .iter()
            .find(|e| e.kind == Kind::Lobby && e.name == "TicketLogin")
            .unwrap();
        let message = encode_message(login, &HashMap::new()).unwrap();
        assert_eq!(&message[..2], &[1, 0x62]);
        let record = wrap_scert(0x0b, &message, 0, None, 3).unwrap();
        // A TCP frame to MLS as the template.
        let mut frame = vec![0u8; 54];
        frame[12] = 0x08;
        frame[14] = 0x45;
        frame[16..18].copy_from_slice(&40u16.to_be_bytes());
        frame[23] = 6;
        frame[26..30].copy_from_slice(&[10, 0, 0, 2]);
        frame[30..34].copy_from_slice(&[192, 0, 2, 1]);
        frame[34..36].copy_from_slice(&5000u16.to_be_bytes());
        frame[36..38].copy_from_slice(&10075u16.to_be_bytes());
        frame[46] = 5 << 4;
        let built = replace_payload(&frame, &record).unwrap();
        assert_eq!(locate_payload(&built).map(|p| p.2), Some(record.len()));
        // The IPv4 checksum checks out: the header sums to 0xffff.
        assert_eq!(fold(sum16(&built, 14, 34)), 0);
        let d = super::super::dissect::dissect(
            &built,
            &super::super::dissect::Context {
                knowledge: &k,
                keys: &[],
            },
        );
        assert_eq!(d.summary.messages, ["TicketLogin"]);
    }

    #[test]
    fn encodes_values_as_typed() {
        let f = |kind: &str, length: usize| field("x", kind, 0, length);
        assert_eq!(encode_value(&f("uint", 2), "0x1234").unwrap(), [0x34, 0x12]);
        assert_eq!(encode_value(&f("int", 4), "-1").unwrap(), [0xff; 4]);
        assert_eq!(encode_value(&f("bool", 1), "yes").unwrap(), [1]);
        assert_eq!(
            encode_value(&f("string", 4), "\"SEALS\"").unwrap(),
            b"SEA\0"
        );
        assert_eq!(
            encode_value(&f("f32", 4), "1.5").unwrap(),
            1.5f32.to_le_bytes()
        );
        let mut named = f("uint", 4);
        named.options = vec![
            "MediusSuccess (0)".into(),
            "MediusLoginFailed (-995)".into(),
        ];
        assert_eq!(
            encode_value(&named, "MediusLoginFailed").unwrap(),
            (-995i32).to_le_bytes()
        );
        assert!(parse_hex("0x01 02,03").unwrap() == [1, 2, 3] && parse_hex("1").is_err());
    }
}
