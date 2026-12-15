//! Decodes a captured Ethernet frame into layers, as Wireshark does (`web/src/contrib/network/dissect.ts`, a port of
//! Code Designer's PacketDissector.cs): Ethernet, ARP or IPv4, ICMP, TCP or UDP, and then what online games send
//! over them: DHCP and DNS, DNAS's TLS connection, and the Medius servers' SCERT records with the Medius lobby, DME
//! and game messages inside. The protocol's tables and every explanation come from the console pack
//! (`knowledge.rs`), so another game's pack labels its own traffic.

use super::{
    knowledge::{Knowledge, PayloadField, Protocol},
    rc4,
};

#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub value: String,
}

fn field(name: &str, value: impl Into<String>) -> Field {
    Field {
        name: name.to_owned(),
        value: value.into(),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Layer {
    pub label: String,
    /// The protocol's accent colour.
    pub color: u32,
    /// The bytes the layer covers in the frame, for highlighting.
    pub offset: usize,
    pub length: usize,
    pub fields: Vec<Field>,
    /// What this layer or message is for, when known.
    pub about: Option<String>,
}

/// A frame in one line, for the packet table.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub protocol: String,
    /// The server the frame is to or from (MUIS, MAS, MLS, DME, NAT, DNAS, DNS), or "".
    pub server: String,
    pub source: String,
    pub destination: String,
    pub info: String,
    /// Message names, for searching.
    pub messages: Vec<String>,
    /// What the frame is for: its innermost explained layer.
    pub about: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dissection {
    pub layers: Vec<Layer>,
    pub summary: Summary,
}

pub mod colors {
    pub const ETHERNET: u32 = 0x5b9bd5;
    pub const ARP: u32 = 0xe6a23c;
    pub const IP: u32 = 0x67c23a;
    pub const ICMP: u32 = 0x909399;
    pub const TCP: u32 = 0xe6a23c;
    pub const UDP: u32 = 0x409eff;
    pub const DATA: u32 = 0x909399;
    pub const DNS: u32 = 0xb5c9e8;
    pub const DHCP: u32 = 0xb5c9e8;
    pub const TLS: u32 = 0x7ec699;
    pub const SCERT: u32 = 0xc792ea;
    pub const MEDIUS: u32 = 0xff9580;
    pub const GAME: u32 = 0xf2c55c;
    pub const SCERT_PAYLOAD: u32 = 0xb5c9e8;
}

// ── Byte helpers ─────────────────────────────────────────────────────────────

fn u16be(b: &[u8], o: usize) -> u32 {
    if o + 1 < b.len() {
        (b[o] as u32) << 8 | b[o + 1] as u32
    } else {
        0
    }
}
fn u16le(b: &[u8], o: usize) -> u32 {
    if o + 1 < b.len() {
        b[o] as u32 | (b[o + 1] as u32) << 8
    } else {
        0
    }
}
fn u32be(b: &[u8], o: usize) -> u32 {
    if o + 3 < b.len() {
        u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
    } else {
        0
    }
}
fn u32le(b: &[u8], o: usize) -> u32 {
    if o + 3 < b.len() {
        u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
    } else {
        0
    }
}
pub fn hx(v: u64, digits: usize) -> String {
    format!("{v:0digits$X}")
}
fn mac(b: &[u8], o: usize) -> String {
    if o + 6 <= b.len() {
        b[o..o + 6]
            .iter()
            .map(|x| hx(*x as u64, 2))
            .collect::<Vec<_>>()
            .join(":")
    } else {
        "00:00:00:00:00:00".into()
    }
}
fn ip4(b: &[u8], o: usize) -> String {
    if o + 4 <= b.len() {
        format!("{}.{}.{}.{}", b[o], b[o + 1], b[o + 2], b[o + 3])
    } else {
        "0.0.0.0".into()
    }
}
fn latin1(b: &[u8]) -> String {
    b.iter().map(|&c| c as char).collect()
}
fn cstr(b: &[u8]) -> String {
    latin1(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())])
}

fn ether_type_name(t: u32) -> &'static str {
    match t {
        0x0800 => "IPv4",
        0x0806 => "ARP",
        0x86dd => "IPv6",
        _ => "Unknown",
    }
}
fn ip_proto_name(p: u8) -> &'static str {
    match p {
        1 => "ICMP",
        6 => "TCP",
        17 => "UDP",
        _ => "Unknown",
    }
}
fn icmp_type_name(t: u8) -> &'static str {
    match t {
        0 => "Echo Reply",
        3 => "Destination Unreachable",
        8 => "Echo Request",
        11 => "Time Exceeded",
        _ => "Other",
    }
}

/// What the dissection in progress uses: the packs' knowledge and the RC4 session keys (64 bytes each) it tries on
/// encrypted SCERT records.
pub struct Context<'a> {
    pub knowledge: &'a Knowledge,
    pub keys: &'a [Vec<u8>],
}

impl Context<'_> {
    /// The server for a port pair, preferring the destination (DNS replies come from port 53).
    fn server(&self, src: u16, dst: u16) -> String {
        let name = |p: u16| self.knowledge.server(p).map(|(_, s)| s.name.clone());
        if name(src).as_deref() == Some("DNS") {
            return "DNS".into();
        }
        name(dst).or_else(|| name(src)).unwrap_or_default()
    }

    /// The protocol whose SCERT records a port pair carries.
    fn scert(&self, src: u16, dst: u16) -> Option<&Protocol> {
        [dst, src].into_iter().find_map(|p| {
            self.knowledge
                .server(p)
                .filter(|(_, s)| s.scert)
                .map(|(p, _)| p)
        })
    }
}

/// Decodes one Ethernet frame (from the destination MAC).
pub fn dissect(frame: &[u8], cx: &Context) -> Dissection {
    let mut layers = Vec::new();
    let mut s = Summary::default();
    if frame.len() < 14 {
        s.protocol = "???".into();
        s.info = "Frame too short".into();
        return Dissection { layers, summary: s };
    }
    let ether_type = u16be(frame, 12);
    layers.push(Layer {
        label: "Ethernet II".into(),
        color: colors::ETHERNET,
        offset: 0,
        length: 14,
        fields: vec![
            field("Destination", mac(frame, 0)),
            field("Source", mac(frame, 6)),
            field(
                "Type",
                format!(
                    "0x{} ({})",
                    hx(ether_type as u64, 4),
                    ether_type_name(ether_type)
                ),
            ),
        ],
        about: None,
    });
    s.source = mac(frame, 6);
    s.destination = mac(frame, 0);
    match ether_type {
        0x0806 => arp(frame, 14, &mut layers, &mut s),
        0x0800 => ipv4(frame, 14, cx, &mut layers, &mut s),
        _ => {
            s.protocol = format!("ETH(0x{})", hx(ether_type as u64, 4));
            s.info = format!(
                "EtherType 0x{} ({})",
                hx(ether_type as u64, 4),
                ether_type_name(ether_type)
            );
        }
    }
    s.about = layers
        .iter()
        .rev()
        .find_map(|l| l.about.clone())
        .unwrap_or_default();
    Dissection { layers, summary: s }
}

// ── ARP / IPv4 / ICMP / TCP / UDP ────────────────────────────────────────────

fn arp(b: &[u8], off: usize, layers: &mut Vec<Layer>, s: &mut Summary) {
    s.protocol = "ARP".into();
    if b.len() < off + 28 {
        s.info = "Truncated ARP".into();
        return;
    }
    let op = u16be(b, off + 6);
    let (sender, target) = (ip4(b, off + 14), ip4(b, off + 24));
    s.info = match op {
        1 => format!("Who has {target}? Tell {sender}"),
        2 => format!("{sender} is at {}", mac(b, off + 8)),
        _ => format!("ARP opcode {op}"),
    };
    layers.push(Layer {
        label: "ARP".into(),
        color: colors::ARP,
        offset: off,
        length: 28,
        about: match op {
            1 => Some(format!(
                "Asks which network card has {target}, so frames can be addressed to it."
            )),
            2 => Some("Answers an ARP question with this card's address.".into()),
            _ => None,
        },
        fields: vec![
            field(
                "Opcode",
                match op {
                    1 => "1 (Request)".into(),
                    2 => "2 (Reply)".into(),
                    _ => op.to_string(),
                },
            ),
            field("Sender MAC", mac(b, off + 8)),
            field("Sender IP", sender),
            field("Target MAC", mac(b, off + 18)),
            field("Target IP", target),
        ],
    });
}

fn ipv4(b: &[u8], off: usize, cx: &Context, layers: &mut Vec<Layer>, s: &mut Summary) {
    if b.len() < off + 20 {
        s.protocol = "IPv4".into();
        s.info = "Truncated IPv4 header".into();
        return;
    }
    let ihl = (b[off] & 0x0f) as usize * 4;
    let total_len = u16be(b, off + 2) as usize;
    let proto = b[off + 9];
    let (src, dst) = (ip4(b, off + 12), ip4(b, off + 16));
    let id = u16be(b, off + 4);
    let flags_frag = u16be(b, off + 6);
    layers.push(Layer {
        label: "Internet Protocol Version 4".into(),
        color: colors::IP,
        offset: off,
        length: ihl,
        about: None,
        fields: vec![
            field("Version", (b[off] >> 4).to_string()),
            field("Header Length", format!("{ihl} bytes")),
            field("Total Length", total_len.to_string()),
            field("Identification", format!("0x{} ({id})", hx(id as u64, 4))),
            field(
                "Flags",
                format!("0x{}", hx(((flags_frag >> 13) & 7) as u64, 1)),
            ),
            field("Fragment Offset", (flags_frag & 0x1fff).to_string()),
            field("TTL", b[off + 8].to_string()),
            field("Protocol", format!("{proto} ({})", ip_proto_name(proto))),
            field("Source Address", src.clone()),
            field("Destination Address", dst.clone()),
        ],
    });
    s.source = src.clone();
    s.destination = dst.clone();
    s.protocol = format!("IP({proto})");
    s.info = format!("{src} → {dst}  {}", ip_proto_name(proto));
    let pay = off + ihl;
    match proto {
        1 => {
            s.protocol = "ICMP".into();
            if b.len() >= pay + 8 {
                let t = b[pay];
                s.info = format!("{} (type {t}, code {})", icmp_type_name(t), b[pay + 1]);
                layers.push(Layer {
                    label: "Internet Control Message Protocol".into(),
                    color: colors::ICMP,
                    offset: pay,
                    length: 8.min(b.len() - pay),
                    about: match t {
                        8 => Some("A ping: is that host there?".into()),
                        0 => Some("The answer to a ping.".into()),
                        _ => None,
                    },
                    fields: vec![
                        field("Type", format!("{t} ({})", icmp_type_name(t))),
                        field("Code", b[pay + 1].to_string()),
                        field(
                            "Identifier",
                            format!("0x{}", hx(u16be(b, pay + 4) as u64, 4)),
                        ),
                        field("Sequence", u16be(b, pay + 6).to_string()),
                    ],
                });
            }
        }
        6 => tcp(b, pay, total_len, ihl, &src, &dst, cx, layers, s),
        17 => udp(b, pay, &src, &dst, cx, layers, s),
        _ => {}
    }
}

fn data_layer(off: usize, len: usize) -> Layer {
    Layer {
        label: format!("Data ({len} bytes)"),
        color: colors::DATA,
        offset: off,
        length: len,
        fields: vec![field("Length", format!("{len} bytes"))],
        about: None,
    }
}

#[allow(clippy::too_many_arguments)]
fn tcp(
    b: &[u8],
    off: usize,
    total_len: usize,
    ihl: usize,
    src_ip: &str,
    dst_ip: &str,
    cx: &Context,
    layers: &mut Vec<Layer>,
    s: &mut Summary,
) {
    s.protocol = "TCP".into();
    if b.len() < off + 20 {
        s.info = "Truncated TCP header".into();
        return;
    }
    let (src_port, dst_port) = (u16be(b, off) as u16, u16be(b, off + 2) as u16);
    let data_off = (b[off + 12] >> 4) as usize * 4;
    let flags = b[off + 13];
    let flag_names: Vec<&str> = ["FIN", "SYN", "RST", "PSH", "ACK", "URG"]
        .iter()
        .enumerate()
        .filter(|(i, _)| flags & (1 << i) != 0)
        .map(|(_, n)| *n)
        .collect();
    let server = cx.server(src_port, dst_port);
    let syn = flags & 0x02 != 0;
    let about = if syn && flags & 0x10 == 0 {
        Some(format!(
            "Opens a connection{} (the first step of TCP's three-way handshake).",
            if server.is_empty() {
                String::new()
            } else {
                format!(" to the {server} server")
            }
        ))
    } else if syn {
        Some("Accepts the connection (the second step of the handshake).".into())
    } else if flags & 0x04 != 0 {
        Some("Resets (abandons) the connection.".into())
    } else if flags & 0x01 != 0 {
        Some("Closes this side of the connection.".into())
    } else {
        None
    };
    layers.push(Layer {
        label: if server.is_empty() {
            "Transmission Control Protocol".into()
        } else {
            format!(
                "Transmission Control Protocol  [{server} :{}]",
                src_port.max(dst_port)
            )
        },
        color: colors::TCP,
        offset: off,
        length: data_off,
        about,
        fields: vec![
            field("Source Port", src_port.to_string()),
            field("Destination Port", dst_port.to_string()),
            field("Sequence Number", u32be(b, off + 4).to_string()),
            field("Acknowledgment", u32be(b, off + 8).to_string()),
            field("Header Length", format!("{data_off} bytes")),
            field(
                "Flags",
                format!(
                    "0x{} ({})",
                    hx(flags as u64, 2),
                    if flag_names.is_empty() {
                        "none".into()
                    } else {
                        flag_names.join(", ")
                    }
                ),
            ),
            field("Window", u16be(b, off + 14).to_string()),
        ],
    });
    let pay = off + data_off;
    // The IP total length leaves out Ethernet padding.
    let pay_len = (total_len as isize - ihl as isize - data_off as isize)
        .min(b.len() as isize - pay as isize);
    s.server = server.clone();
    s.source = format!("{src_ip}:{src_port}");
    s.destination = format!("{dst_ip}:{dst_port}");
    s.info = format!(
        "{src_port} → {dst_port} [{}] Len={}",
        flag_names.join(", "),
        pay_len.max(0)
    );
    if server == "DNS" {
        s.protocol = "DNS".into();
    }
    if pay_len <= 0 {
        return;
    }
    let pay_len = pay_len as usize;
    let payload = &b[pay..pay + pay_len];
    if !server.is_empty()
        && let Some(p) = cx.scert(src_port, dst_port)
    {
        let records = parse_scert(payload, pay, server == "DME", p, cx.keys);
        if !records.is_empty() {
            scert_layers(&records, &server, p, layers);
            summarize_scert(&records, p, s);
            return;
        }
    }
    if (server == "DNAS" || src_port == 443 || dst_port == 443) && tls(payload, pay, cx, layers, s)
    {
        return;
    }
    if http(payload, pay, layers, s) {
        return;
    }
    layers.push(data_layer(pay, pay_len));
}

fn udp(
    b: &[u8],
    off: usize,
    src_ip: &str,
    dst_ip: &str,
    cx: &Context,
    layers: &mut Vec<Layer>,
    s: &mut Summary,
) {
    s.protocol = "UDP".into();
    if b.len() < off + 8 {
        s.info = "Truncated UDP header".into();
        return;
    }
    let (src_port, dst_port) = (u16be(b, off) as u16, u16be(b, off + 2) as u16);
    let udp_len = u16be(b, off + 4) as usize;
    let server = cx.server(src_port, dst_port);
    layers.push(Layer {
        label: if server.is_empty() {
            "User Datagram Protocol".into()
        } else {
            format!("User Datagram Protocol  [{server}]")
        },
        color: colors::UDP,
        offset: off,
        length: 8,
        about: None,
        fields: vec![
            field("Source Port", src_port.to_string()),
            field("Destination Port", dst_port.to_string()),
            field("Length", udp_len.to_string()),
        ],
    });
    // The UDP length, not the frame's, bounds the payload (no Ethernet padding).
    let pay_len = udp_len
        .saturating_sub(8)
        .min(b.len().saturating_sub(off + 8));
    let pay = off + 8;
    s.server = server.clone();
    s.source = format!("{src_ip}:{src_port}");
    s.destination = format!("{dst_ip}:{dst_port}");
    s.info = format!("{src_port} → {dst_port} Len={pay_len}");
    if pay_len == 0 {
        return;
    }
    let payload = &b[pay..pay + pay_len];
    if (src_port == 53 || dst_port == 53 || server == "DNS") && dns(payload, pay, cx, layers, s) {
        return;
    }
    if matches!(src_port, 67 | 68)
        && matches!(dst_port, 67 | 68)
        && dhcp(payload, pay, cx, layers, s)
    {
        return;
    }
    // SCERT over UDP (NAT, the DME's aux channel): only a payload that is whole records.
    if let Some(p) = cx.scert(src_port, dst_port) {
        let records = parse_scert(payload, pay, server == "DME", p, cx.keys);
        if !records.is_empty() && records.iter().map(|r| r.frame_length).sum::<usize>() == pay_len {
            scert_layers(&records, &server, p, layers);
            summarize_scert(&records, p, s);
            return;
        }
    }
    layers.push(data_layer(pay, pay_len));
}

// ── DNS / DHCP ───────────────────────────────────────────────────────────────

/// A DNS name at `p` (following compression pointers): the name and where the name ends in place.
fn dns_name(m: &[u8], mut p: usize) -> Option<(String, usize)> {
    let mut labels = Vec::new();
    let mut end: Option<usize> = None;
    for _ in 0..32 {
        if p >= m.len() {
            return None;
        }
        let n = m[p] as usize;
        if n == 0 {
            return Some((labels.join("."), end.unwrap_or(p + 1)));
        }
        if n & 0xc0 == 0xc0 {
            if p + 1 >= m.len() {
                return None;
            }
            end.get_or_insert(p + 2);
            p = (n & 0x3f) << 8 | m[p + 1] as usize;
            continue;
        }
        if p + 1 + n > m.len() {
            return None;
        }
        labels.push(latin1(&m[p + 1..p + 1 + n]));
        p += 1 + n;
    }
    None
}

fn dns_type(t: u32) -> String {
    match t {
        1 => "A".into(),
        5 => "CNAME".into(),
        12 => "PTR".into(),
        15 => "MX".into(),
        16 => "TXT".into(),
        28 => "AAAA".into(),
        33 => "SRV".into(),
        _ => format!("type {t}"),
    }
}

fn dns(m: &[u8], base: usize, cx: &Context, layers: &mut Vec<Layer>, s: &mut Summary) -> bool {
    if m.len() < 12 {
        return false;
    }
    let id = u16be(m, 0);
    let flags = u16be(m, 2);
    let (qd, an) = (u16be(m, 4), u16be(m, 6));
    let response = flags & 0x8000 != 0;
    let mut fields = vec![
        field("Transaction Id", format!("0x{}", hx(id as u64, 4))),
        field(
            "Flags",
            format!(
                "0x{} ({}, rcode {})",
                hx(flags as u64, 4),
                if response { "response" } else { "query" },
                flags & 0xf
            ),
        ),
        field("Questions", qd.to_string()),
        field("Answers", an.to_string()),
    ];
    let mut p = 12;
    let mut query = String::new();
    for _ in 0..qd {
        let Some((name, end)) = dns_name(m, p).filter(|(_, e)| e + 4 <= m.len()) else {
            break;
        };
        let t = u16be(m, end);
        if query.is_empty() {
            query = name.clone();
        }
        fields.push(field("Query", format!("{name} ({})", dns_type(t))));
        p = end + 4;
    }
    let mut answers = Vec::new();
    for _ in 0..an {
        let Some((name, end)) = dns_name(m, p).filter(|(_, e)| e + 10 <= m.len()) else {
            break;
        };
        let t = u16be(m, end);
        let len = u16be(m, end + 8) as usize;
        let data = end + 10;
        if data + len > m.len() {
            break;
        }
        let value = if t == 1 && len == 4 {
            ip4(m, data)
        } else if t == 5 {
            dns_name(m, data)
                .map(|(n, _)| n)
                .unwrap_or_else(|| "?".into())
        } else {
            format!("{len} bytes")
        };
        if t == 1 {
            answers.push(value.clone());
        }
        fields.push(field(
            "Answer",
            format!("{name} {} {value} (TTL {})", dns_type(t), u32be(m, end + 4)),
        ));
        p = data + len;
    }
    let host = (!query.is_empty())
        .then(|| {
            cx.knowledge
                .protocols
                .iter()
                .find_map(|p| p.host_explained(&query))
        })
        .flatten();
    let host_note = host.map(|h| format!(" {h}")).unwrap_or_default();
    layers.push(Layer {
        label: format!(
            "Domain Name System ({})",
            if response { "response" } else { "query" }
        ),
        color: colors::DNS,
        offset: base,
        length: m.len(),
        fields,
        about: Some(if response {
            if query.is_empty() {
                format!("A DNS answer.{host_note}")
            } else {
                let at = if answers.is_empty() {
                    "(no address)".into()
                } else {
                    answers.join(", ")
                };
                format!("{query} is at {at}.{host_note}")
            }
        } else {
            format!(
                "Looks up the address of {}.{host_note}",
                if query.is_empty() { "a host" } else { &query }
            )
        }),
    });
    s.protocol = "DNS".into();
    if s.server.is_empty() {
        s.server = "DNS".into();
    }
    s.info = format!(
        "{} 0x{} {query}{}",
        if response { "Response" } else { "Query" },
        hx(id as u64, 4),
        if response {
            format!(
                " ({an} answer{}{})",
                if an == 1 { "" } else { "s" },
                if answers.is_empty() {
                    String::new()
                } else {
                    format!(": {}", answers.join(", "))
                }
            )
        } else {
            String::new()
        }
    );
    if !query.is_empty() {
        s.messages.push(query);
    }
    true
}

fn dhcp(m: &[u8], base: usize, cx: &Context, layers: &mut Vec<Layer>, s: &mut Summary) -> bool {
    if m.len() < 240 || u32be(m, 236) != 0x6382_5363 {
        return false;
    }
    let mut fields = vec![
        field(
            "Op",
            if m[0] == 1 {
                "1 (Request)"
            } else {
                "2 (Reply)"
            },
        ),
        field("Transaction Id", format!("0x{}", hx(u32be(m, 4) as u64, 8))),
        field("Client Address", ip4(m, 12)),
        field("Your Address", ip4(m, 16)),
        field("Client MAC", mac(m, 28)),
    ];
    let mut t = 0u8;
    let mut p = 240;
    while p < m.len() {
        let code = m[p];
        if code == 255 {
            break;
        }
        if code == 0 {
            p += 1;
            continue;
        }
        let len = m.get(p + 1).copied().unwrap_or(0) as usize;
        let v = &m[(p + 2).min(m.len())..(p + 2 + len).min(m.len())];
        match code {
            53 => t = v.first().copied().unwrap_or(0),
            50 => fields.push(field("Requested Address", ip4(v, 0))),
            54 => fields.push(field("Server", ip4(v, 0))),
            1 => fields.push(field("Subnet Mask", ip4(v, 0))),
            3 => fields.push(field("Router", ip4(v, 0))),
            6 => fields.push(field(
                "DNS Servers",
                (0..len / 4)
                    .map(|i| ip4(v, i * 4))
                    .collect::<Vec<_>>()
                    .join(", "),
            )),
            51 => fields.push(field("Lease", format!("{} s", u32be(v, 0)))),
            12 => fields.push(field("Host Name", latin1(v))),
            _ => {}
        }
        p += 2 + len;
    }
    let known = cx
        .knowledge
        .primary()
        .and_then(|p| p.dhcp_types.get(&t))
        .cloned();
    fields.insert(
        1,
        field(
            "Message Type",
            match &known {
                Some((name, _)) => format!("{t} ({name})"),
                None => t.to_string(),
            },
        ),
    );
    layers.push(Layer {
        label: format!(
            "DHCP {}",
            known.as_ref().map(|k| k.0.as_str()).unwrap_or("")
        )
        .trim()
        .to_owned(),
        color: colors::DHCP,
        offset: base,
        length: m.len(),
        fields,
        about: known.as_ref().map(|k| k.1.clone()),
    });
    s.protocol = "DHCP".into();
    s.server = "DHCP".into();
    s.info = format!(
        "DHCP {}{}",
        known
            .as_ref()
            .map(|k| k.0.clone())
            .unwrap_or_else(|| t.to_string()),
        if t == 2 || t == 5 {
            format!(" {}", ip4(m, 16))
        } else {
            String::new()
        }
    );
    if let Some((name, _)) = known {
        s.messages.push(name);
    }
    true
}

// ── DNAS: TLS and HTTP ───────────────────────────────────────────────────────

fn cipher(c: u32) -> Option<&'static str> {
    Some(match c {
        0x0004 => "RSA_WITH_RC4_128_MD5",
        0x0005 => "RSA_WITH_RC4_128_SHA",
        0x0009 => "RSA_WITH_DES_CBC_SHA",
        0x000a => "RSA_WITH_3DES_EDE_CBC_SHA",
        0x002f => "RSA_WITH_AES_128_CBC_SHA",
        0x0035 => "RSA_WITH_AES_256_CBC_SHA",
        0x010080 => "SSL2_RC4_128_WITH_MD5",
        0x0700c0 => "SSL2_DES_192_EDE3_CBC_WITH_MD5",
        0x060040 => "SSL2_DES_64_CBC_WITH_MD5",
        _ => return None,
    })
}

fn tls_version(major: u8, minor: u8) -> String {
    match (major, minor) {
        (3, 0) => "SSL 3.0".into(),
        (3, m) => format!("TLS 1.{}", m - 1),
        (0, 2) => "SSL 2.0".into(),
        (a, b) => format!("{a}.{b}"),
    }
}

/// The TLS records of the DNAS connection. False when the payload is not TLS.
fn tls(m: &[u8], base: usize, cx: &Context, layers: &mut Vec<Layer>, s: &mut Summary) -> bool {
    let p = cx.knowledge.primary();
    let content = |t: u8| -> Option<(String, String)> {
        let name = match t {
            20 => "Change Cipher Spec",
            21 => "Alert",
            22 => "Handshake",
            23 => "Application Data",
            _ => return None,
        };
        let about = p
            .and_then(|p| p.tls_content.get(&t))
            .map(|c| c.1.clone())
            .unwrap_or_default();
        Some((name.into(), about))
    };
    let handshake = |t: u8| p.and_then(|p| p.tls_handshake.get(&t)).cloned();
    // An SSLv2-format ClientHello: [0x80|len hi][len lo][1][version][cipher specs len][session id len][challenge len]...
    if m.len() >= 11 && m[0] & 0x80 != 0 && m[2] == 1 {
        let len = ((m[0] & 0x7f) as usize) << 8 | m[1] as usize;
        let spec_len = u16be(m, 5) as usize;
        let mut specs = Vec::new();
        let mut i = 0;
        while i + 3 <= spec_len && 11 + i + 3 <= m.len() {
            let c = (m[11 + i] as u32) << 16 | (m[12 + i] as u32) << 8 | m[13 + i] as u32;
            specs.push(
                cipher(c)
                    .map(str::to_owned)
                    .unwrap_or_else(|| format!("0x{}", hx(c as u64, 6))),
            );
            i += 3;
        }
        let about = format!(
            "{} {}",
            p.map(|p| p.ssl2_hello_about.clone()).unwrap_or_default(),
            handshake(1).map(|h| h.1).unwrap_or_default()
        );
        layers.push(Layer {
            label: "SSLv2 ClientHello".into(),
            color: colors::TLS,
            offset: base,
            length: (len + 2).min(m.len()),
            about: Some(about.trim().to_owned()).filter(|a| !a.is_empty()),
            fields: vec![
                field("Length", format!("{len} bytes")),
                field("Version", tls_version(m[3], m[4])),
                field(
                    "Cipher Suites",
                    if specs.is_empty() {
                        "(none)".into()
                    } else {
                        specs.join(", ")
                    },
                ),
            ],
        });
        s.protocol = "TLS".into();
        s.info = "ClientHello (SSLv2 format)".into();
        s.messages.push("ClientHello".into());
        return true;
    }
    let mut at = 0;
    let mut names = Vec::new();
    let mut records = Vec::new();
    while at + 5 <= m.len() {
        let t = m[at];
        let Some((cname, cabout)) = content(t) else {
            break;
        };
        if m[at + 1] != 3 {
            break;
        }
        let len = u16be(m, at + 3) as usize;
        let body = &m[at + 5..(at + 5 + len).min(m.len())];
        let mut fields = vec![
            field("Content Type", format!("{t} ({cname})")),
            field("Version", tls_version(m[at + 1], m[at + 2])),
            field(
                "Length",
                format!(
                    "{len} bytes{}",
                    if body.len() < len {
                        format!(" ({} in this segment)", body.len())
                    } else {
                        String::new()
                    }
                ),
            ),
        ];
        let mut label = cname.clone();
        let mut about = cabout;
        if t == 22 {
            // Handshake messages in the clear: [type][length:u24]. After ChangeCipherSpec they are encrypted.
            let hs_len = if body.len() >= 4 {
                (body[1] as usize) << 16 | (body[2] as usize) << 8 | body[3] as usize
            } else {
                usize::MAX
            };
            match body
                .first()
                .and_then(|&b| handshake(b))
                .filter(|_| hs_len.saturating_add(4) <= len)
            {
                Some((hname, habout)) => {
                    label = hname.clone();
                    about = habout;
                    fields.push(field("Handshake Type", format!("{} ({hname})", body[0])));
                    if (body[0] == 1 || body[0] == 2) && body.len() >= 39 {
                        fields.push(field("Hello Version", tls_version(body[4], body[5])));
                        let sid = body[38] as usize;
                        if body[0] == 2 && body.len() >= 39 + sid + 2 {
                            let c = u16be(body, 39 + sid);
                            fields.push(field(
                                "Cipher Suite",
                                format!(
                                    "0x{} ({})",
                                    hx(c as u64, 4),
                                    cipher(c).unwrap_or("unknown")
                                ),
                            ));
                        }
                    }
                }
                None => {
                    label = "Encrypted Handshake (Finished)".into();
                    about = handshake(20).map(|h| h.1).unwrap_or_default();
                }
            }
        }
        names.push(label.clone());
        records.push(Layer {
            label: format!("TLS  {label}"),
            color: colors::TLS,
            offset: base + at,
            length: (5 + len).min(m.len() - at),
            fields,
            about: Some(about).filter(|a| !a.is_empty()),
        });
        at += 5 + len;
    }
    if names.is_empty() {
        return false;
    }
    layers.push(Layer {
        label: "Transport Layer Security (DNAS)".into(),
        color: colors::TLS,
        offset: base,
        length: m.len(),
        about: p.map(|p| p.tls_about.clone()).filter(|a| !a.is_empty()),
        fields: vec![field("Records", names.len().to_string())],
    });
    layers.extend(records);
    s.protocol = "TLS".into();
    s.info = names.join(", ");
    s.messages.extend(names);
    true
}

/// Plain HTTP (a patch or news server, or DNAS run without TLS).
fn http(m: &[u8], base: usize, layers: &mut Vec<Layer>, s: &mut Summary) -> bool {
    let head = latin1(&m[..m.len().min(512)]);
    let first = head.split("\r\n").next().unwrap_or("").to_owned();
    let request = ["GET ", "POST ", "HEAD ", "PUT "]
        .iter()
        .any(|v| first.starts_with(v))
        && (first.ends_with(" HTTP/1.0") || first.ends_with(" HTTP/1.1"));
    let response = (first.starts_with("HTTP/1.0 ") || first.starts_with("HTTP/1.1 "))
        && first.len() >= 12
        && first[9..12].chars().all(|c| c.is_ascii_digit());
    if !request && !response {
        return false;
    }
    let header_end = head.find("\r\n\r\n").unwrap_or(head.len());
    let fields = head[..header_end]
        .split("\r\n")
        .enumerate()
        .map(|(i, line)| match line.find(':') {
            Some(colon) if i > 0 => field(&line[..colon], line[colon + 1..].trim()),
            _ => field(if i == 0 { "Line" } else { "Header" }, line),
        })
        .collect();
    layers.push(Layer {
        label: format!(
            "Hypertext Transfer Protocol ({})",
            if request { "request" } else { "response" }
        ),
        color: colors::DNS,
        offset: base,
        length: m.len(),
        fields,
        about: Some(
            if request {
                "An HTTP request."
            } else {
                "An HTTP reply."
            }
            .into(),
        ),
    });
    s.protocol = "HTTP".into();
    s.info = first;
    true
}

// ── SCERT ────────────────────────────────────────────────────────────────────

/// Whether a record type's payload is an app message (on a game (DME) connection, the peer relay records too).
pub fn is_app_record(t: u8, dme: bool) -> bool {
    matches!(t, 0x0a | 0x0b | 0x3b | 0x3c)
        || dme && matches!(t, 0x02 | 0x03 | 0x04 | 0x32 | 0x33 | 0x34 | 0x0c)
}

/// Bytes before the app payload: APP_SINGLE's u16 target and APP_LIST's [count][u16 x count].
fn app_prefix(t: u8, payload: &[u8]) -> usize {
    match t {
        0x03 | 0x33 => 2,
        0x04 | 0x34 => payload.first().map(|n| 1 + *n as usize * 2).unwrap_or(1),
        _ => 0,
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct MediusMessage {
    pub cls: u8,
    pub class_name: String,
    pub kind: u8,
    pub type_name: String,
    pub frame_offset: usize,
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct DmeMessage {
    pub cls: u8,
    pub id: u8,
    pub name: String,
    pub display: String,
    pub fields: Vec<Field>,
    pub frame_offset: usize,
    pub length: usize,
    pub game: bool,
    pub description: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScertRecord {
    pub kind: u8,
    pub type_name: String,
    pub encrypted: bool,
    pub payload_length: usize,
    pub hash: Option<u32>,
    /// Which session key decrypted it (an index into the keys given), when one did.
    pub decrypted_with: Option<usize>,
    pub medius: Option<MediusMessage>,
    pub dme: Option<Vec<DmeMessage>>,
    pub payload_fields: Vec<Field>,
    pub frame_offset: usize,
    pub frame_length: usize,
}

/// The SCERT records in a TCP or UDP payload; stops at the first that is not whole or not a known type.
pub fn parse_scert(
    payload: &[u8],
    frame_base: usize,
    dme_connection: bool,
    p: &Protocol,
    keys: &[Vec<u8>],
) -> Vec<ScertRecord> {
    let mut out = Vec::new();
    let mut off = 0;
    while off + 3 <= payload.len() {
        let raw = payload[off];
        let encrypted = raw & 0x80 != 0;
        let kind = raw & 0x7f;
        let Some(type_name) = p.rt_msg_type.get(&kind) else {
            break;
        };
        let len = u16le(payload, off + 1) as usize;
        let hdr = if encrypted { 7 } else { 3 };
        let total = hdr + len;
        if off + total > payload.len() {
            break;
        }
        let mut record = ScertRecord {
            kind,
            type_name: type_name.clone(),
            encrypted,
            payload_length: len,
            hash: encrypted.then(|| u32be(payload, off + 3)),
            decrypted_with: None,
            medius: None,
            dme: None,
            payload_fields: Vec::new(),
            frame_offset: frame_base + off,
            frame_length: total,
        };
        let mut body = payload[off + hdr..off + total].to_vec();
        if encrypted && len > 0 {
            let hash = [
                payload[off + 3],
                payload[off + 4],
                payload[off + 5],
                payload[off + 6],
            ];
            for (k, key) in keys.iter().enumerate() {
                let plain = rc4::decrypt(key, &hash, &body);
                if rc4::hash_matches(&plain, &hash) {
                    body = plain;
                    record.decrypted_with = Some(k);
                    break;
                }
            }
        }
        let readable = !encrypted || record.decrypted_with.is_some();
        let app = is_app_record(kind, dme_connection);
        if app && dme_connection {
            // Ciphertext never parses to its end, so encrypted records stay unlabelled.
            let prefix = app_prefix(kind, &body);
            if prefix < len {
                record.dme = parse_dme_app(&body[prefix..], frame_base + off + hdr + prefix, p);
            }
        } else if app && len >= 2 {
            let (cls, m_type) = (body[0], body[1]);
            // An encrypted record's class and type bytes are ciphertext: only believe a plausible pair.
            if readable || plausible_medius(p, cls, m_type) {
                let schema = p.medius_schemas.get(&((m_type as u32) << 8 | cls as u32));
                record.medius = Some(MediusMessage {
                    cls,
                    class_name: class_name(p, cls),
                    kind: m_type,
                    type_name: medius_type_name(p, cls, m_type),
                    frame_offset: frame_base + off + hdr,
                    fields: schema
                        .map(|s| payload_fields(p, s, &body[2..]))
                        .unwrap_or_default(),
                });
            }
        } else if !app
            && len > 0
            && readable
            && let Some(schema) = p.scert_schemas.get(&kind)
        {
            record.payload_fields = payload_fields(p, schema, &body);
        }
        out.push(record);
        off += total;
    }
    out
}

/// PS2-era names for Lobby ids newer Medius reused (TicketLogin, not InvitePlayerToClan).
fn ps2_lobby(t: u8) -> Option<&'static str> {
    Some(match t {
        0x62 => "TicketLogin",
        0x63 => "TicketLoginResponse",
        0x64 => "GetUniverse",
        0x65 => "GetUniverseResponse",
        _ => return None,
    })
}

fn class_table(p: &Protocol, cls: u8) -> Option<&std::collections::HashMap<u8, String>> {
    match cls {
        0 | 3 => Some(&p.dme),
        1 | 2 | 5 => Some(&p.lobby),
        4 => Some(&p.lobby_ext),
        _ => None,
    }
}

fn plausible_medius(p: &Protocol, cls: u8, t: u8) -> bool {
    let Some(table) = class_table(p, cls) else {
        return false;
    };
    (matches!(cls, 1 | 2 | 5) && ps2_lobby(t).is_some()) || table.contains_key(&t)
}

pub fn medius_type_name(p: &Protocol, cls: u8, t: u8) -> String {
    if matches!(cls, 1 | 2 | 5)
        && let Some(n) = ps2_lobby(t)
    {
        return n.into();
    }
    if let Some(n) = class_table(p, cls).and_then(|tb| tb.get(&t)) {
        return n.clone();
    }
    ps2_lobby(t)
        .map(str::to_owned)
        .or_else(|| p.lobby.get(&t).cloned())
        .or_else(|| p.lobby_ext.get(&t).cloned())
        .or_else(|| p.dme.get(&t).cloned())
        .unwrap_or_else(|| format!("0x{}", hx(t as u64, 2)))
}

pub fn class_name(p: &Protocol, cls: u8) -> String {
    p.net_message_class
        .get(&cls)
        .map(|n| n.trim_start_matches("MessageClass").to_owned())
        .unwrap_or_else(|| format!("0x{}", hx(cls as u64, 2)))
}

/// A Medius or SCERT payload read against its layout.
pub fn payload_fields(p: &Protocol, schema: &[PayloadField], payload: &[u8]) -> Vec<Field> {
    let mut fields = Vec::new();
    let mut off = 0;
    for f in schema {
        if off >= payload.len() {
            if !f.optional {
                break;
            }
            continue;
        }
        let avail = f.length.min(payload.len() - off);
        let bytes = &payload[off..off + avail];
        let value = match f.kind.as_str() {
            "uint" | "bool" => {
                let v = bytes
                    .iter()
                    .enumerate()
                    .fold(0u64, |v, (i, b)| v + ((*b as u64) << (8 * i)));
                if f.kind == "bool" {
                    if v != 0 {
                        "true".into()
                    } else {
                        "false".into()
                    }
                } else {
                    match f
                        .enumeration
                        .as_ref()
                        .and_then(|e| p.enums.get(e))
                        .and_then(|e| {
                            // Status codes are signed: show MediusLoginFailed's -995, not 4294966301.
                            let signed = if avail == 4 && v > 0x7fff_ffff {
                                v as i64 - (1 << 32)
                            } else {
                                v as i64
                            };
                            e.get(&(v as i64))
                                .or_else(|| e.get(&signed))
                                .map(|n| (signed, n))
                        }) {
                        Some((shown, name)) => format!("{shown} ({name})"),
                        None => format!("{v} (0x{v:X})"),
                    }
                }
            }
            "asciiz" => {
                let t = cstr(bytes);
                if t.is_empty() { "(empty)".into() } else { t }
            }
            _ => {
                let printable =
                    !bytes.is_empty() && bytes.iter().all(|&c| c == 0 || (0x20..0x7f).contains(&c));
                let hex = bytes
                    .iter()
                    .map(|b| hx(*b as u64, 2))
                    .collect::<Vec<_>>()
                    .join(" ");
                if printable {
                    let text: Vec<u8> = bytes.iter().copied().filter(|&c| c != 0).collect();
                    format!("{hex}  \"{}\"", latin1(&text))
                } else {
                    hex
                }
            }
        };
        fields.push(field(&f.name, value));
        off += f.length;
    }
    fields
}

// ── DME ──────────────────────────────────────────────────────────────────────

fn type_width(t: &str) -> usize {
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

fn f32le(d: &[u8], o: usize) -> f32 {
    f32::from_le_bytes([d[o], d[o + 1], d[o + 2], d[o + 3]])
}

fn num(v: f32) -> String {
    if v.fract() == 0. && v.abs() < 1e15 {
        format!("{}", v as i64)
    } else {
        let r = (v as f64 * 100.).round() / 100.;
        format!("{r}")
    }
}

/// A game field's value as dme_objects.py shows it.
pub fn decode_value(t: &str, d: &[u8]) -> String {
    if t.starts_with("str:") || t == "cstr" {
        return format!("\"{}\"", cstr(d));
    }
    if t == "hex" {
        return d.iter().map(|c| hx(*c as u64, 2)).collect();
    }
    if d.len() < type_width(t) {
        return "?".into();
    }
    match t {
        "u8" => d[0].to_string(),
        "s8" => (d[0] as i8).to_string(),
        "u16" => u16le(d, 0).to_string(),
        "s16" => (u16le(d, 0) as u16 as i16).to_string(),
        "u32" => {
            let v = u32le(d, 0);
            if v > 0xffff {
                format!("0x{}", hx(v as u64, 8))
            } else {
                v.to_string()
            }
        }
        "s32" => (u32le(d, 0) as i32).to_string(),
        "f32" => num(f32le(d, 0)),
        "vec3" => format!(
            "({}, {}, {})",
            num(f32le(d, 0)),
            num(f32le(d, 4)),
            num(f32le(d, 8))
        ),
        _ => d.iter().map(|c| hx(*c as u64, 2)).collect(),
    }
}

/// One DME app payload split into its messages, as dme_objects.split does: object update, create and destroy, end
/// of batch, ping, server version, and the game's messages. None when it does not parse to its end (ciphertext,
/// unknown ids).
pub fn parse_dme_app(app: &[u8], frame_base: usize, p: &Protocol) -> Option<Vec<DmeMessage>> {
    let mut msgs = Vec::new();
    let mut at = 0;
    while at < app.len() {
        if at + 2 > app.len() {
            return None;
        }
        let (cls, id) = (app[at], app[at + 1]);
        let mut msg = DmeMessage {
            cls,
            id,
            name: String::new(),
            display: String::new(),
            fields: Vec::new(),
            frame_offset: frame_base + at,
            length: 0,
            game: false,
            description: String::new(),
        };
        let len;
        if cls == 0 {
            let name = p.dme_app.get(&id)?.clone();
            match id {
                0x00 => {
                    len = (app.len() - at).min(2 + 16);
                    let text = cstr(&app[at + 2..at + len]);
                    msg.fields.push(field("Version", text.clone()));
                    msg.display = format!("ServerVersion \"{text}\"");
                }
                0x01 => {
                    len = (app.len() - at).min(2 + 8);
                    let b = &app[at + 2..at + len];
                    if b.len() >= 4 {
                        msg.fields
                            .push(field("Time Of Send", u32le(b, 0).to_string()));
                    }
                    if b.len() >= 5 {
                        msg.fields.push(field("Ping Instance", b[4].to_string()));
                    }
                    if b.len() >= 6 {
                        msg.fields.push(field(
                            "Request Echo",
                            if b[5] != 0 { "true" } else { "false" },
                        ));
                    }
                    msg.display = if b.len() >= 6 && b[5] == 0 {
                        "Ping (echo)".into()
                    } else {
                        "Ping".into()
                    };
                }
                0x03 => {
                    if at + 6 > app.len() {
                        return None;
                    }
                    let (t, n) = (app[at + 2], app[at + 3]);
                    let obj = u16le(app, at + 4);
                    let c = p.game.object_classes.get(&t)?;
                    msg.fields.push(field("Class", format!("{t} ({})", c.name)));
                    msg.fields.push(field(
                        "Object Id",
                        format!("0x{} ({obj})", hx(obj as u64, 2)),
                    ));
                    let mut q = at + 6;
                    for _ in 0..n {
                        let f = c.fields.get(*app.get(q)? as usize)?;
                        if q + 1 + f.size > app.len() {
                            return None;
                        }
                        msg.fields.push(field(
                            &f.name,
                            decode_value(&f.kind, &app[q + 1..q + 1 + f.size]),
                        ));
                        q += 1 + f.size;
                    }
                    len = q - at;
                    msg.display = format!("ObjectUpdate {} #{obj}", c.name);
                }
                0x04 => {
                    if at + 38 > app.len() {
                        return None;
                    }
                    let (owner, t) = (app[at + 2], app[at + 3]);
                    let obj = u32le(app, at + 10) & 0xffff;
                    let obj_name = cstr(&app[at + 22..at + 38]);
                    let c = p.game.object_classes.get(&t)?;
                    if at + 38 + c.record_size() > app.len() {
                        return None;
                    }
                    msg.fields.push(field("Owner", owner.to_string()));
                    msg.fields.push(field("Class", format!("{t} ({})", c.name)));
                    msg.fields.push(field(
                        "Object Id",
                        format!("0x{} ({obj})", hx(obj as u64, 2)),
                    ));
                    msg.fields.push(field(
                        "Stamp",
                        format!("0x{}", hx(u32le(app, at + 14) as u64, 8)),
                    ));
                    msg.fields.push(field("Object Name", obj_name.clone()));
                    let mut q = at + 38;
                    for f in &c.fields {
                        msg.fields
                            .push(field(&f.name, decode_value(&f.kind, &app[q..q + f.size])));
                        q += f.size;
                    }
                    len = q - at;
                    msg.display = format!("ObjectCreate {obj_name} #{obj}");
                }
                0x0a => {
                    if at + 4 > app.len() {
                        return None;
                    }
                    let obj = u16le(app, at + 2);
                    msg.fields.push(field(
                        "Object Id",
                        format!("0x{} ({obj})", hx(obj as u64, 2)),
                    ));
                    len = 4;
                    msg.display = format!("ObjectDestroy #{obj}");
                }
                0x05 => len = 2,
                _ => return None,
            }
            msg.name = name;
        } else if cls == 2
            && let Some(def) = p.game.messages.get(&id)
        {
            let size = def.size.unwrap_or(app.len() - at - 2);
            if at + 2 + size > app.len() {
                return None;
            }
            let data = &app[at + 2..at + 2 + size];
            for f in &def.fields {
                let w = type_width(&f.kind);
                if f.offset > data.len() || (w > 0 && f.offset + w > data.len()) {
                    continue;
                }
                let bytes = if w > 0 {
                    &data[f.offset..f.offset + w]
                } else {
                    &data[f.offset..]
                };
                msg.fields
                    .push(field(&f.name, decode_value(&f.kind, bytes)));
            }
            len = 2 + size;
            msg.name = def.name.clone();
            msg.game = true;
            msg.description = def.description.clone();
        } else {
            return None;
        }
        if msg.display.is_empty() {
            msg.display = msg.name.clone();
        }
        msg.length = len;
        msgs.push(msg);
        at += len;
    }
    (!msgs.is_empty()).then_some(msgs)
}

// ── SCERT layers and summary ─────────────────────────────────────────────────

fn record_display(r: &ScertRecord) -> String {
    if let Some(m) = &r.medius {
        return format!("{}({})", r.type_name, m.type_name);
    }
    if let Some(d) = &r.dme {
        let mut names: Vec<&str> = Vec::new();
        for m in d {
            if !names.contains(&m.name.as_str()) {
                names.push(&m.name);
            }
        }
        return format!("{}({})", r.type_name, names.join(", "));
    }
    if r.encrypted && r.decrypted_with.is_none() {
        format!("{} (encrypted)", r.type_name)
    } else {
        r.type_name.clone()
    }
}

fn scert_layers(records: &[ScertRecord], server: &str, p: &Protocol, layers: &mut Vec<Layer>) {
    let phase = p.phase(server);
    let game = if p.game.name.is_empty() {
        "Game".to_owned()
    } else {
        p.game.name.clone()
    };
    for r in records {
        let hdr = if r.encrypted { 7 } else { 3 };
        let display = record_display(r);
        let note = if r.encrypted && r.decrypted_with.is_none() {
            " Its payload is RC4-encrypted with the key from SERVER_CRYPTKEY_PEER; add that key under Session Keys to read it."
        } else {
            ""
        };
        let about = match p.scert_explained(&r.type_name) {
            Some(a) => format!("{a}{note}"),
            None if !note.is_empty() => note.trim().to_owned(),
            None => p.scert_about.clone(),
        };
        layers.push(Layer {
            label: format!("SCERT [{server}]  {display}"),
            color: colors::SCERT,
            offset: r.frame_offset,
            length: hdr,
            about: Some(about).filter(|a| !a.is_empty()),
            fields: vec![
                field(
                    "Server",
                    phase
                        .map(|ph| format!("{server} ({})", ph.name))
                        .unwrap_or_else(|| server.to_owned()),
                ),
                field(
                    "Message Type",
                    format!("0x{} — {display}", hx(r.kind as u64, 2)),
                ),
                field(
                    "Encrypted",
                    if !r.encrypted {
                        "No".into()
                    } else {
                        format!(
                            "Yes (hash: 0x{}){}",
                            hx(r.hash.unwrap_or(0) as u64, 8),
                            r.decrypted_with
                                .map(|k| format!(", decrypted with session key {}", k + 1))
                                .unwrap_or_default()
                        )
                    },
                ),
                field("Payload Length", format!("{} bytes", r.payload_length)),
            ],
        });
        if let Some(dme) = &r.dme {
            for d in dme {
                let mut fields = vec![
                    field(
                        "Message Class",
                        format!("0x{} — {}", hx(d.cls as u64, 2), class_name(p, d.cls)),
                    ),
                    field(
                        "Message Id",
                        format!("0x{} — {}", hx(d.id as u64, 2), d.name),
                    ),
                    field("Length", format!("{} bytes", d.length)),
                ];
                fields.extend(d.fields.iter().cloned());
                layers.push(Layer {
                    label: if d.game {
                        format!("Game [{game}]  {}", d.display)
                    } else {
                        format!("DME  {}", d.display)
                    },
                    color: if d.game { colors::GAME } else { colors::MEDIUS },
                    offset: d.frame_offset,
                    length: d.length,
                    about: if d.game {
                        Some(d.description.clone()).filter(|a| !a.is_empty())
                    } else {
                        p.dme_about.get(&d.name).cloned()
                    },
                    fields,
                });
            }
        } else if let Some(m) = &r.medius {
            let pay_len = r.payload_length.saturating_sub(2);
            let mut fields = vec![
                field(
                    "Message Class",
                    format!("0x{} — {}", hx(m.cls as u64, 2), m.class_name),
                ),
                field(
                    "Message Type",
                    format!("0x{} — {}", hx(m.kind as u64, 2), m.type_name),
                ),
                field("Payload Length", format!("{pay_len} bytes")),
            ];
            fields.extend(m.fields.iter().cloned());
            layers.push(Layer {
                label: format!("Medius [{}]  {}", m.class_name, m.type_name),
                color: colors::MEDIUS,
                offset: m.frame_offset,
                length: 2,
                about: p
                    .medius_explained(&m.type_name)
                    .or_else(|| p.class_about.get(&m.class_name).cloned()),
                fields,
            });
            if m.fields.is_empty() && pay_len > 0 {
                layers.push(Layer {
                    label: format!("Medius Payload ({pay_len} bytes)"),
                    color: colors::DATA,
                    offset: m.frame_offset + 2,
                    length: pay_len,
                    fields: vec![field("Length", format!("{pay_len} bytes"))],
                    about: None,
                });
            }
        } else if !r.payload_fields.is_empty() {
            let mut fields = vec![field("Length", format!("{} bytes", r.payload_length))];
            fields.extend(r.payload_fields.iter().cloned());
            layers.push(Layer {
                label: format!("SCERT Payload — {}", r.type_name),
                color: colors::SCERT_PAYLOAD,
                offset: r.frame_offset + hdr,
                length: r.payload_length,
                fields,
                about: None,
            });
        } else if r.payload_length > 0 {
            layers.push(Layer {
                label: format!("SCERT Payload ({} bytes)", r.payload_length),
                color: colors::DATA,
                offset: r.frame_offset + hdr,
                length: r.payload_length,
                fields: vec![field("Length", format!("{} bytes", r.payload_length))],
                about: None,
            });
        }
    }
}

fn summarize_scert(records: &[ScertRecord], _: &Protocol, s: &mut Summary) {
    let mut proto = "SCERT";
    for r in records {
        if let Some(d) = &r.dme {
            s.messages.extend(d.iter().map(|m| m.display.clone()));
            proto = if d.iter().any(|m| m.game) {
                "Game"
            } else if proto == "Game" {
                proto
            } else {
                "DME"
            };
        } else if let Some(m) = &r.medius {
            s.messages.push(m.type_name.clone());
            if proto == "SCERT" {
                proto = "Medius";
            }
        } else {
            s.messages.push(
                if r.encrypted && r.decrypted_with.is_none() && is_app_record(r.kind, true) {
                    format!("{} (encrypted)", r.type_name)
                } else {
                    r.type_name.clone()
                },
            );
        }
    }
    s.protocol = proto.into();
    const SHOWN: usize = 4;
    s.info = s
        .messages
        .iter()
        .take(SHOWN)
        .cloned()
        .collect::<Vec<_>>()
        .join(", ");
    if s.messages.len() > SHOWN {
        s.info
            .push_str(&format!(" (+{} more)", s.messages.len() - SHOWN));
    }
}

/// Keep-alives and bare TCP ACKs, which "Hide noise" leaves out.
pub fn is_noise(info: &str) -> bool {
    use std::sync::OnceLock;
    static NOISE: OnceLock<regex::Regex> = OnceLock::new();
    NOISE
        .get_or_init(|| {
            regex::Regex::new(
                r"^(\d+ → \d+ \[[A-Z, ]*\] Len=0|((RT_MSG_(CLIENT|SERVER)_ECHO|Ping( \(echo\))?|EndOfBatch)(, )?)+)$",
            )
            .expect("the noise pattern")
        })
        .is_match(info)
}

#[cfg(test)]
mod tests {
    use super::{super::knowledge::ps2_knowledge, *};

    /// An Ethernet/IPv4/TCP frame from 10.0.0.2:5000 to `dst_port` carrying `payload`.
    fn tcp_frame(dst_port: u16, payload: &[u8]) -> Vec<u8> {
        let mut f = vec![0u8; 14 + 20 + 20];
        f[12] = 0x08;
        let ip = 14;
        f[ip] = 0x45;
        let total = 20 + 20 + payload.len();
        f[ip + 2..ip + 4].copy_from_slice(&(total as u16).to_be_bytes());
        f[ip + 8] = 64;
        f[ip + 9] = 6;
        f[ip + 12..ip + 16].copy_from_slice(&[10, 0, 0, 2]);
        f[ip + 16..ip + 20].copy_from_slice(&[192, 0, 2, 1]);
        let t = ip + 20;
        f[t..t + 2].copy_from_slice(&5000u16.to_be_bytes());
        f[t + 2..t + 4].copy_from_slice(&dst_port.to_be_bytes());
        f[t + 12] = 5 << 4;
        f[t + 13] = 0x18;
        f.extend_from_slice(payload);
        f
    }

    #[test]
    fn labels_a_medius_lobby_message() {
        let k = ps2_knowledge();
        let cx = Context {
            knowledge: &k,
            keys: &[],
        };
        // RT_MSG_CLIENT_APP_TOSERVER (0x0b) carrying Lobby (class 1) message 0x62: TicketLogin, the PS2-era name.
        let medius = [0x01u8, 0x62, 0x00, 0x00];
        let mut record = vec![0x0b, medius.len() as u8, 0];
        record.extend_from_slice(&medius);
        let d = dissect(&tcp_frame(10075, &record), &cx);
        assert_eq!(d.summary.server, "MLS");
        assert_eq!(d.summary.protocol, "Medius");
        assert_eq!(d.summary.messages, ["TicketLogin"]);
        let labels: Vec<&str> = d.layers.iter().map(|l| l.label.as_str()).collect();
        assert!(labels.iter().any(|l| l.starts_with("SCERT [MLS]")));
        assert!(labels.contains(&"Medius [Lobby]  TicketLogin"));
    }

    #[test]
    fn reads_an_encrypted_record_with_its_session_key() {
        let k = ps2_knowledge();
        let key: Vec<u8> = (0..64u8)
            .map(|i| i.wrapping_mul(13).wrapping_add(7))
            .collect();
        let plain = [0x01u8, 0x62, 0x00, 0x00];
        let (cipher, hash) = rc4::encrypt(&key, 3, &plain);
        let mut record = vec![0x8b, cipher.len() as u8, 0];
        record.extend_from_slice(&hash);
        record.extend_from_slice(&cipher);
        let frame = tcp_frame(10075, &record);
        let without = dissect(
            &frame,
            &Context {
                knowledge: &k,
                keys: &[],
            },
        );
        assert!(without.summary.messages.iter().all(|m| m != "TicketLogin"));
        let with = dissect(
            &frame,
            &Context {
                knowledge: &k,
                keys: &[key],
            },
        );
        assert_eq!(with.summary.messages, ["TicketLogin"]);
        assert!(with.layers.iter().any(|l| {
            l.fields
                .iter()
                .any(|f| f.value.contains("decrypted with session key 1"))
        }));
    }

    #[test]
    fn decodes_game_values_and_spots_noise() {
        assert_eq!(decode_value("f32", &1.5f32.to_le_bytes()), "1.5");
        assert_eq!(decode_value("s16", &(-2i16).to_le_bytes()), "-2");
        assert_eq!(
            decode_value("u32", &0x12345678u32.to_le_bytes()),
            "0x12345678"
        );
        assert_eq!(decode_value("str:8", b"SEAL\0\0\0\0"), "\"SEAL\"");
        assert!(is_noise("5000 → 10075 [ACK] Len=0"));
        assert!(is_noise("RT_MSG_CLIENT_ECHO, RT_MSG_SERVER_ECHO"));
        assert!(!is_noise("TicketLogin"));
    }
}
