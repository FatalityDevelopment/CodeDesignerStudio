//! .pcapng files, Wireshark's own format: a file is a row of blocks, each with its type and length, in sections that
//! say their byte order and list their interfaces. Reading takes every kind of packet block and skips the blocks it
//! does not know; a file cut short gives the packets before the cut. Saved captures are plain Ethernet, each packet
//! with its direction in its flags, so nothing of a frame is lost (a .pcap keeps no destination address).

use super::pcap::{
    CapturedFrame, Direction, LINKTYPE_ETHERNET, LINKTYPE_SLL, direction_from_ports, from_sll,
};

/// A section header's type: the same in both byte orders.
const SECTION: u32 = 0x0a0d_0d0a;
const INTERFACE: u32 = 1;
const OLD_PACKET: u32 = 2;
const SIMPLE_PACKET: u32 = 3;
const ENHANCED_PACKET: u32 = 6;
const BYTE_ORDER: u32 = 0x1a2b_3c4d;

/// Options: an interface's time resolution and the seconds its times start at, a packet's flags.
const IF_TSRESOL: u16 = 9;
const IF_TSOFFSET: u16 = 14;
const PACKET_FLAGS: u16 = 2;
/// The flags' direction bits.
const INBOUND: u32 = 1;
const OUTBOUND: u32 = 2;
const SHB_USERAPPL: u16 = 4;

/// Whether a file is a .pcapng, by its first bytes.
pub fn is_pcapng(file: &[u8]) -> bool {
    file.starts_with(&SECTION.to_be_bytes())
}

/// Bytes in the section's byte order; None past the end.
#[derive(Clone, Copy)]
struct Reader<'a> {
    data: &'a [u8],
    little: bool,
}

impl<'a> Reader<'a> {
    fn bytes(&self, at: usize, length: usize) -> Option<&'a [u8]> {
        self.data.get(at..at.checked_add(length)?)
    }

    fn u16(&self, at: usize) -> Option<u16> {
        let b = self.bytes(at, 2)?.try_into().ok()?;
        Some(if self.little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let b = self.bytes(at, 4)?.try_into().ok()?;
        Some(if self.little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }

    /// The value of the option `code` in the list at `at`.
    fn option(&self, mut at: usize, code: u16) -> Option<&'a [u8]> {
        loop {
            let (found, length) = (self.u16(at)?, usize::from(self.u16(at + 2)?));
            if found == 0 {
                return None;
            }
            let value = self.bytes(at + 4, length)?;
            if found == code {
                return Some(value);
            }
            at += 4 + length.next_multiple_of(4);
        }
    }
}

/// What a section's packets need to know of the interface they came in on.
struct Interface {
    link: u32,
    /// The most bytes kept of a packet (0: all).
    snap: usize,
    /// Time units in a second.
    per_second: u128,
    /// Seconds to add to each time.
    offset: i64,
}

impl Interface {
    fn read(body: Reader) -> Option<Self> {
        let resolution = body
            .option(8, IF_TSRESOL)
            .and_then(|v| v.first().copied())
            .unwrap_or(6);
        let power = u32::from(resolution & 0x7f);
        let per_second = if resolution & 0x80 != 0 {
            1u128.checked_shl(power)
        } else {
            10u128.checked_pow(power)
        };
        let offset = body
            .option(8, IF_TSOFFSET)
            .and_then(|v| <[u8; 8]>::try_from(v).ok())
            .map(|b| {
                if body.little {
                    i64::from_le_bytes(b)
                } else {
                    i64::from_be_bytes(b)
                }
            })
            .unwrap_or(0);
        Some(Self {
            link: u32::from(body.u16(0)?),
            snap: body.u32(4)? as usize,
            // A resolution no clock has (10^-39 and finer): its times mean nothing here.
            per_second: per_second.filter(|p| *p > 0).unwrap_or(u128::MAX),
            offset,
        })
    }

    fn microseconds(&self, time: u64) -> u64 {
        let time = u128::from(time);
        let (seconds, rest) = (time / self.per_second, time % self.per_second);
        let us = seconds * 1_000_000
            + rest
                .checked_mul(1_000_000)
                .map_or(0, |r| r / self.per_second);
        let us = i128::try_from(us).unwrap_or(i128::MAX);
        us.saturating_add(i128::from(self.offset) * 1_000_000)
            .clamp(0, i128::from(u64::MAX)) as u64
    }
}

/// A packet as its block gives it.
struct Packet<'a> {
    interface: usize,
    /// In the interface's units; None when the block has no time.
    time: Option<u64>,
    data: &'a [u8],
    flags: u32,
}

fn packet<'a>(kind: u32, body: Reader<'a>, interfaces: &[Interface]) -> Option<Packet<'a>> {
    if kind == SIMPLE_PACKET {
        // All of it was kept, or as much as the interface keeps; what is after it is padding.
        let whole = body.u32(0)? as usize;
        let kept = match interfaces.first()?.snap {
            0 => whole,
            snap => whole.min(snap),
        };
        return Some(Packet {
            interface: 0,
            time: None,
            data: body.bytes(4, kept)?,
            flags: 0,
        });
    }
    let interface = if kind == OLD_PACKET {
        u32::from(body.u16(0)?)
    } else {
        body.u32(0)?
    };
    let kept = body.u32(12)? as usize;
    let data = body.bytes(20, kept)?;
    let flags = body
        .option(20 + kept.next_multiple_of(4), PACKET_FLAGS)
        .and_then(|v| <[u8; 4]>::try_from(v).ok())
        .map(|b| {
            if body.little {
                u32::from_le_bytes(b)
            } else {
                u32::from_be_bytes(b)
            }
        })
        .unwrap_or(0);
    Some(Packet {
        interface: interface as usize,
        time: Some(u64::from(body.u32(4)?) << 32 | u64::from(body.u32(8)?)),
        data,
        flags,
    })
}

/// The frames in a .pcapng file. `server_ports` says which way the frames went that do not say it themselves.
pub fn read_pcapng(file: &[u8], server_ports: &[u16]) -> Result<Vec<CapturedFrame>, String> {
    let mut frames = Vec::new();
    let mut interfaces: Vec<Interface> = Vec::new();
    let mut section = Reader {
        data: file,
        little: true,
    };
    let mut started = false;
    let mut last_time = 0;
    // The link type of packets that cannot be shown, for when there are no others.
    let mut unknown_link = None;
    let mut at = 0;
    while let Some(kind) = section.u32(at) {
        if kind == SECTION {
            // Its byte order is its own, and its length is in it.
            let Some(magic) = section.u32(at + 8) else {
                break;
            };
            if magic != BYTE_ORDER {
                section.little = !section.little;
                if magic.swap_bytes() != BYTE_ORDER {
                    break;
                }
            }
            interfaces.clear();
            if section.u16(at + 12) != Some(1) {
                break;
            }
            started = true;
        }
        if !started {
            break;
        }
        let Some(length) = section.u32(at + 4).map(|l| l as usize) else {
            break;
        };
        // The type, the length before and after, and what is between them.
        if length < 12 || !length.is_multiple_of(4) {
            break;
        }
        let Some(body) = section.bytes(at + 8, length - 12) else {
            break;
        };
        let body = Reader {
            data: body,
            ..section
        };
        match kind {
            // One that cannot be read still takes its number.
            INTERFACE => interfaces.push(Interface::read(body).unwrap_or(Interface {
                link: u32::MAX,
                snap: 0,
                per_second: 1_000_000,
                offset: 0,
            })),
            OLD_PACKET | SIMPLE_PACKET | ENHANCED_PACKET => {
                if let Some(p) = packet(kind, body, &interfaces)
                    && let Some(interface) = interfaces.get(p.interface)
                {
                    // A packet without a time came after the one before it.
                    let timestamp_us = p.time.map_or(last_time, |t| interface.microseconds(t));
                    last_time = timestamp_us;
                    let said = match p.flags & 3 {
                        INBOUND => Some(Direction::Rx),
                        OUTBOUND => Some(Direction::Tx),
                        _ => None,
                    };
                    match interface.link {
                        LINKTYPE_ETHERNET => frames.push(CapturedFrame {
                            direction: said
                                .unwrap_or_else(|| direction_from_ports(p.data, server_ports)),
                            timestamp_us,
                            data: p.data.to_vec(),
                        }),
                        LINKTYPE_SLL => frames.push(from_sll(p.data, timestamp_us)),
                        other => unknown_link = Some(other),
                    }
                }
            }
            _ => {}
        }
        at += length;
    }
    if !started {
        return Err("This is not a .pcapng file, or it is damaged at its start.".into());
    }
    match unknown_link {
        Some(link) if frames.is_empty() => Err(format!(
            "This capture's link type is {link}; only Ethernet (1) and Linux cooked (113) captures open here."
        )),
        _ => Ok(frames),
    }
}

fn block(out: &mut Vec<u8>, kind: u32, body: &[u8]) {
    let length = (12 + body.len().next_multiple_of(4)) as u32;
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(&length.to_le_bytes());
    out.extend_from_slice(body);
    out.resize(out.len().next_multiple_of(4), 0);
    out.extend_from_slice(&length.to_le_bytes());
}

fn option(body: &mut Vec<u8>, code: u16, value: &[u8]) {
    body.extend_from_slice(&code.to_le_bytes());
    body.extend_from_slice(&(value.len() as u16).to_le_bytes());
    body.extend_from_slice(value);
    body.resize(body.len().next_multiple_of(4), 0);
}

const END_OF_OPTIONS: [u8; 4] = [0; 4];

/// A .pcapng file of these frames (one Ethernet interface, microseconds, little-endian).
pub fn write_pcapng(frames: &[CapturedFrame]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut body = Vec::new();
    body.extend_from_slice(&BYTE_ORDER.to_le_bytes());
    body.extend_from_slice(&1u16.to_le_bytes());
    body.extend_from_slice(&0u16.to_le_bytes());
    // The section's length: not said.
    body.extend_from_slice(&u64::MAX.to_le_bytes());
    option(&mut body, SHB_USERAPPL, b"Code Designer Studio");
    body.extend_from_slice(&END_OF_OPTIONS);
    block(&mut out, SECTION, &body);

    body.clear();
    body.extend_from_slice(&(LINKTYPE_ETHERNET as u16).to_le_bytes());
    body.extend_from_slice(&[0; 2]);
    body.extend_from_slice(&0u32.to_le_bytes());
    option(&mut body, IF_TSRESOL, &[6]);
    body.extend_from_slice(&END_OF_OPTIONS);
    block(&mut out, INTERFACE, &body);

    for f in frames {
        body.clear();
        body.extend_from_slice(&0u32.to_le_bytes());
        body.extend_from_slice(&((f.timestamp_us >> 32) as u32).to_le_bytes());
        body.extend_from_slice(&(f.timestamp_us as u32).to_le_bytes());
        body.extend_from_slice(&(f.data.len() as u32).to_le_bytes());
        body.extend_from_slice(&(f.data.len() as u32).to_le_bytes());
        body.extend_from_slice(&f.data);
        body.resize(body.len().next_multiple_of(4), 0);
        let flags = match f.direction {
            Direction::Rx => INBOUND,
            Direction::Tx => OUTBOUND,
        };
        option(&mut body, PACKET_FLAGS, &flags.to_le_bytes());
        body.extend_from_slice(&END_OF_OPTIONS);
        block(&mut out, ENHANCED_PACKET, &body);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file made by hand, in either byte order.
    struct File {
        little: bool,
        bytes: Vec<u8>,
    }

    impl File {
        fn new(little: bool) -> Self {
            let mut f = Self {
                little,
                bytes: Vec::new(),
            };
            f.section();
            f
        }

        fn n16(&self, v: u16) -> [u8; 2] {
            if self.little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        }

        fn n32(&self, v: u32) -> [u8; 4] {
            if self.little {
                v.to_le_bytes()
            } else {
                v.to_be_bytes()
            }
        }

        fn block(&mut self, kind: u32, body: &[u8]) {
            assert_eq!(body.len() % 4, 0);
            let length = self.n32(12 + body.len() as u32);
            let kind = self.n32(kind);
            for part in [&kind[..], &length, body, &length] {
                self.bytes.extend_from_slice(part);
            }
        }

        fn section(&mut self) {
            let body = [
                &self.n32(BYTE_ORDER)[..],
                &self.n16(1),
                &self.n16(0),
                &[0xff; 8],
            ]
            .concat();
            self.block(SECTION, &body);
        }

        /// An interface with these options, each already padded.
        fn interface(&mut self, link: u16, snap: u32, options: &[(u16, &[u8])]) {
            let mut body = [&self.n16(link)[..], &[0, 0], &self.n32(snap)].concat();
            for (code, value) in options {
                body.extend_from_slice(&self.n16(*code));
                body.extend_from_slice(&self.n16(value.len() as u16));
                body.extend_from_slice(value);
                body.resize(body.len().next_multiple_of(4), 0);
            }
            if !options.is_empty() {
                body.extend_from_slice(&[0; 4]);
            }
            self.block(INTERFACE, &body);
        }

        fn enhanced(&mut self, interface: u32, time: u64, data: &[u8], flags: Option<u32>) {
            let mut body = [
                self.n32(interface),
                self.n32((time >> 32) as u32),
                self.n32(time as u32),
                self.n32(data.len() as u32),
                self.n32(data.len() as u32 + 100),
            ]
            .concat();
            body.extend_from_slice(data);
            body.resize(body.len().next_multiple_of(4), 0);
            if let Some(flags) = flags {
                // A comment first, to be stepped over.
                body.extend_from_slice(&[&self.n16(1)[..], &self.n16(5), b"hello\0\0\0"].concat());
                body.extend_from_slice(
                    &[
                        &self.n16(PACKET_FLAGS)[..],
                        &self.n16(4),
                        &self.n32(flags),
                        &[0; 4],
                    ]
                    .concat(),
                );
            }
            self.block(ENHANCED_PACKET, &body);
        }
    }

    const FRAME: [u8; 17] = [
        1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 0x88, 0x99, 0xaa, 0xbb, 0xcc,
    ];

    #[test]
    fn reads_every_packet_block_in_both_byte_orders() {
        for little in [true, false] {
            let mut f = File::new(little);
            // Name resolution and a vendor's own block: not known here.
            f.block(4, &[0; 4]);
            f.interface(1, 0, &[]);
            f.enhanced(0, 1_700_000_000_123_456, &FRAME, Some(INBOUND));
            f.block(0x8000_1234, &[7; 20]);
            f.enhanced(0, 1_700_000_001_000_000, &FRAME, None);
            // A simple packet: its length, its bytes and padding.
            let mut simple = f.n32(17).to_vec();
            simple.extend_from_slice(&FRAME);
            simple.extend_from_slice(&[0; 3]);
            f.block(SIMPLE_PACKET, &simple);
            // An old packet: interface and drops in 16 bits each.
            let time = 1_700_000_002_000_000u64;
            let mut old = [&f.n16(0)[..], &f.n16(9)].concat();
            for v in [(time >> 32) as u32, time as u32, 17, 17] {
                old.extend_from_slice(&f.n32(v));
            }
            old.extend_from_slice(&FRAME);
            old.extend_from_slice(&[0; 3]);
            old.extend_from_slice(&[&f.n16(2)[..], &f.n16(4), &f.n32(OUTBOUND), &[0; 4]].concat());
            f.block(OLD_PACKET, &old);

            let frames = read_pcapng(&f.bytes, &[]).unwrap();
            assert!(frames.iter().all(|x| x.data == FRAME));
            let times: Vec<u64> = frames.iter().map(|x| x.timestamp_us).collect();
            assert_eq!(
                times,
                [
                    1_700_000_000_123_456,
                    1_700_000_001_000_000,
                    1_700_000_001_000_000,
                    1_700_000_002_000_000
                ]
            );
            assert_eq!(frames[0].direction, Direction::Rx);
            assert_eq!(frames[3].direction, Direction::Tx);
        }
    }

    #[test]
    fn each_interface_has_its_own_clock_and_link() {
        let mut f = File::new(true);
        f.interface(1, 0, &[(IF_TSRESOL, &[9])]);
        f.interface(1, 0, &[(IF_TSRESOL, &[0x80 | 10])]);
        f.interface(
            1,
            0,
            &[(IF_TSRESOL, &[3]), (IF_TSOFFSET, &1000i64.to_le_bytes())],
        );
        f.interface(113, 0, &[]);
        f.interface(105, 0, &[]);
        f.enhanced(0, 5_000_001_999, &FRAME, None);
        f.enhanced(1, 3 * 1024 + 512, &FRAME, None);
        f.enhanced(2, 2_500, &FRAME, None);
        let mut cooked = vec![0, 4, 0, 1, 0, 6, 7, 8, 9, 10, 11, 12, 0, 0, 0x88, 0x99];
        cooked.push(0xaa);
        f.enhanced(3, 7, &cooked, None);
        // A radio capture, and an interface the file does not have: left out.
        f.enhanced(4, 7, &FRAME, None);
        f.enhanced(9, 7, &FRAME, None);
        let frames = read_pcapng(&f.bytes, &[]).unwrap();
        let times: Vec<u64> = frames.iter().map(|x| x.timestamp_us).collect();
        assert_eq!(times, [5_000_001, 3_500_000, 1_002_500_000, 7]);
        assert_eq!(frames[3].direction, Direction::Tx);
        assert_eq!(frames[3].data[12..], [0x88, 0x99, 0xaa]);
    }

    #[test]
    fn sections_change_the_byte_order_and_start_their_interfaces_again() {
        let mut f = File::new(true);
        f.interface(105, 0, &[]);
        f.little = false;
        f.section();
        f.interface(1, 0, &[]);
        f.enhanced(0, 42, &FRAME, None);
        let frames = read_pcapng(&f.bytes, &[]).unwrap();
        assert_eq!((frames.len(), frames[0].timestamp_us), (1, 42));
    }

    #[test]
    fn a_simple_packet_is_cut_at_what_its_interface_keeps() {
        let mut f = File::new(true);
        f.interface(1, 16, &[]);
        let mut simple = 1500u32.to_le_bytes().to_vec();
        simple.extend_from_slice(&FRAME[..16]);
        f.block(SIMPLE_PACKET, &simple);
        assert_eq!(read_pcapng(&f.bytes, &[]).unwrap()[0].data, FRAME[..16]);
    }

    #[test]
    fn a_file_cut_or_damaged_anywhere_gives_what_is_before_it() {
        let mut f = File::new(true);
        f.interface(1, 0, &[(IF_TSRESOL, &[6])]);
        let first = f.bytes.len();
        f.enhanced(0, 1, &FRAME, Some(INBOUND));
        let second = f.bytes.len();
        f.enhanced(0, 2, &FRAME, Some(INBOUND));
        for cut in 0..f.bytes.len() {
            let read = read_pcapng(&f.bytes[..cut], &[]).map(|x| x.len());
            // The section's own header is 28 bytes; a cut one is no file.
            if cut >= 28 {
                // Only the length after the packet may be missing.
                let whole = usize::from(cut + 4 >= second) + usize::from(cut + 4 >= f.bytes.len());
                assert_eq!(read, Ok(whole), "cut at {cut} (packets start at {first})");
            }
        }
        // Any byte changed: whatever comes out, nothing panics.
        for at in 0..f.bytes.len() {
            for value in [0, 0x7f, 0xff] {
                let mut broken = f.bytes.clone();
                broken[at] = value;
                let _ = read_pcapng(&broken, &[]);
            }
        }
        assert!(read_pcapng(&[], &[]).is_err());
    }

    #[test]
    fn only_links_that_open_here_are_taken() {
        let mut f = File::new(true);
        f.interface(105, 0, &[]);
        assert_eq!(read_pcapng(&f.bytes, &[]), Ok(Vec::new()));
        f.enhanced(0, 1, &FRAME, None);
        assert!(read_pcapng(&f.bytes, &[]).unwrap_err().contains("105"));
    }

    #[test]
    fn writes_what_it_reads() {
        let frames: Vec<CapturedFrame> =
            [(Direction::Tx, 17), (Direction::Rx, 14), (Direction::Rx, 3)]
                .into_iter()
                .enumerate()
                .map(|(i, (direction, length))| CapturedFrame {
                    direction,
                    timestamp_us: 1_700_000_000_123_456 + i as u64,
                    data: FRAME[..length].to_vec(),
                })
                .collect();
        let file = write_pcapng(&frames);
        assert!(is_pcapng(&file));
        assert_eq!(read_pcapng(&file, &[]).unwrap(), frames);
        // Its first block, byte for byte as the format says.
        assert_eq!(
            file[..12],
            [0x0a, 0x0d, 0x0d, 0x0a, 56, 0, 0, 0, 0x4d, 0x3c, 0x2b, 0x1a]
        );
        assert_eq!(file[52..56], [56, 0, 0, 0]);
    }
}
