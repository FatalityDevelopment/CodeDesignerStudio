//! .pcap files (`web/src/contrib/network/pcap.ts`), as Code Designer's packet viewer read and wrote them. Saved
//! captures use the Linux "cooked" link type (SLL, 113), whose packet type field keeps each frame's direction, and
//! still open in Wireshark. Opening also takes plain Ethernet captures (link type 1), where the direction is worked
//! out from the server ports.

/// Which way a frame went: sent by the console, or received by it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Tx,
    Rx,
}

/// A frame and which way it went.
#[derive(Clone, Debug, PartialEq)]
pub struct CapturedFrame {
    pub direction: Direction,
    /// Microseconds since the Unix epoch.
    pub timestamp_us: u64,
    /// The Ethernet frame.
    pub data: Vec<u8>,
}

const MAGIC_US: u32 = 0xa1b2_c3d4;
const MAGIC_NS: u32 = 0xa1b2_3c4d;
const LINKTYPE_ETHERNET: u32 = 1;
const LINKTYPE_SLL: u32 = 113;
/// SLL packet types: received by this host, and sent by it.
const SLL_HOST: u16 = 0;
const SLL_OUTGOING: u16 = 4;

/// The frames in a .pcap file. `server_ports` says which way an Ethernet capture's frames went.
pub fn read_pcap(file: &[u8], server_ports: &[u16]) -> Result<Vec<CapturedFrame>, String> {
    if file.len() < 24 {
        return Err("This is not a capture file: it is too short.".into());
    }
    let le = u32::from_le_bytes([file[0], file[1], file[2], file[3]]);
    let be = u32::from_be_bytes([file[0], file[1], file[2], file[3]]);
    let little = le == MAGIC_US || le == MAGIC_NS;
    if !little && be != MAGIC_US && be != MAGIC_NS {
        return Err(
            "This is not a .pcap file (pcapng files need saving as .pcap from Wireshark first)."
                .into(),
        );
    }
    let nanos = (if little { le } else { be }) == MAGIC_NS;
    let u32_at = |o: usize| {
        let b = [file[o], file[o + 1], file[o + 2], file[o + 3]];
        if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };
    let link = u32_at(20) & 0xffff;
    if link != LINKTYPE_ETHERNET && link != LINKTYPE_SLL {
        return Err(format!(
            "This capture's link type is {link}; only Ethernet (1) and Linux cooked (113) captures open here."
        ));
    }
    let mut frames = Vec::new();
    let mut off = 24;
    while off + 16 <= file.len() {
        let seconds = u32_at(off) as u64;
        let fraction = u32_at(off + 4) as u64;
        let length = u32_at(off + 8) as usize;
        off += 16;
        if off + length > file.len() {
            break;
        }
        let bytes = file[off..off + length].to_vec();
        off += length;
        let timestamp_us = seconds * 1_000_000 + if nanos { fraction / 1000 } else { fraction };
        frames.push(if link == LINKTYPE_SLL {
            from_sll(&bytes, timestamp_us)
        } else {
            CapturedFrame {
                direction: direction_from_ports(&bytes, server_ports),
                timestamp_us,
                data: bytes,
            }
        });
    }
    Ok(frames)
}

/// A .pcap file of these frames (SLL, microseconds, little-endian).
pub fn write_pcap(frames: &[CapturedFrame]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&MAGIC_US.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&[0; 8]);
    out.extend_from_slice(&65535u32.to_le_bytes());
    out.extend_from_slice(&LINKTYPE_SLL.to_le_bytes());
    for f in frames {
        let r = to_sll(&f.data, f.direction);
        out.extend_from_slice(&((f.timestamp_us / 1_000_000) as u32).to_le_bytes());
        out.extend_from_slice(&((f.timestamp_us % 1_000_000) as u32).to_le_bytes());
        out.extend_from_slice(&(r.len() as u32).to_le_bytes());
        out.extend_from_slice(&(r.len() as u32).to_le_bytes());
        out.extend_from_slice(&r);
    }
    out
}

/// An Ethernet frame as an SLL record: [packet type][ARPHRD_ETHER][address length 6][source MAC + 2 zero bytes]
/// [EtherType], then the frame after its Ethernet header. The destination MAC is not kept.
fn to_sll(frame: &[u8], direction: Direction) -> Vec<u8> {
    let kind = if direction == Direction::Tx {
        SLL_OUTGOING
    } else {
        SLL_HOST
    };
    let mut out = Vec::with_capacity(16 + frame.len());
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    if frame.len() < 14 {
        out.extend_from_slice(&(frame.len().min(8) as u16).to_be_bytes());
        let mut addr = [0u8; 8];
        let n = frame.len().min(8);
        addr[..n].copy_from_slice(&frame[..n]);
        out.extend_from_slice(&addr);
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(frame);
        out.truncate(16 + frame.len());
        return out;
    }
    out.extend_from_slice(&6u16.to_be_bytes());
    out.extend_from_slice(&frame[6..12]);
    out.extend_from_slice(&[0, 0]);
    out.extend_from_slice(&frame[12..14]);
    out.extend_from_slice(&frame[14..]);
    out
}

/// An SLL record back as an Ethernet frame, with a zero destination MAC.
fn from_sll(record: &[u8], timestamp_us: u64) -> CapturedFrame {
    if record.len() < 16 {
        return CapturedFrame {
            direction: Direction::Tx,
            timestamp_us,
            data: record.to_vec(),
        };
    }
    let kind = u16::from_be_bytes([record[0], record[1]]);
    let mut frame = vec![0u8; 14];
    frame[6..12].copy_from_slice(&record[6..12]);
    frame[12..14].copy_from_slice(&record[14..16]);
    frame.extend_from_slice(&record[16..]);
    CapturedFrame {
        direction: if kind == SLL_OUTGOING {
            Direction::Tx
        } else {
            Direction::Rx
        },
        timestamp_us,
        data: frame,
    }
}

/// From a server port: received by the console. To one (or anything else): sent by it.
fn direction_from_ports(frame: &[u8], server_ports: &[u16]) -> Direction {
    if frame.len() < 34 || frame[12] != 0x08 || frame[13] != 0x00 {
        return Direction::Tx;
    }
    let ihl = (frame[14] & 0xf) as usize * 4;
    let proto = frame[23];
    let at = 14 + ihl;
    if (proto == 6 || proto == 17) && frame.len() >= at + 4 {
        let src = u16::from_be_bytes([frame[at], frame[at + 1]]);
        let dst = u16::from_be_bytes([frame[at + 2], frame[at + 3]]);
        if server_ports.contains(&src) {
            return Direction::Rx;
        }
        if server_ports.contains(&dst) {
            return Direction::Tx;
        }
    }
    Direction::Tx
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_reads_a_cooked_capture_keeping_directions() {
        let mut eth = vec![0u8; 14];
        eth[0..6].copy_from_slice(&[0xff; 6]);
        eth[6..12].copy_from_slice(&[1, 2, 3, 4, 5, 6]);
        eth[12..14].copy_from_slice(&[0x08, 0x06]);
        eth.extend_from_slice(&[9; 28]);
        let frames = vec![
            CapturedFrame {
                direction: Direction::Tx,
                timestamp_us: 1_700_000_000_123_456,
                data: eth.clone(),
            },
            CapturedFrame {
                direction: Direction::Rx,
                timestamp_us: 1_700_000_001_000_000,
                data: eth.clone(),
            },
        ];
        let file = write_pcap(&frames);
        let back = read_pcap(&file, &[]).unwrap();
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].direction, Direction::Tx);
        assert_eq!(back[1].direction, Direction::Rx);
        assert_eq!(back[0].timestamp_us, frames[0].timestamp_us);
        // The destination MAC is not kept; the rest is.
        assert_eq!(back[0].data[6..], eth[6..]);
        assert!(read_pcap(b"not a capture file at all", &[]).is_err());
    }
}
