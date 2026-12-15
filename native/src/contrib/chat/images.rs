//! Pictures in the chat: ones the user attaches (pasted, dropped or picked) and ones tools return (a screenshot from
//! an emulator's MCP server). Each is kept once, by its hash, in the chats folder's `images`, so a saved chat shows
//! its thumbnails again; the chat file holds only their paths.

use std::path::{Path, PathBuf};

/// Formats Claude reads, by extension: (extension, media type).
const KINDS: &[(&str, &str)] = &[
    ("png", "image/png"),
    ("jpg", "image/jpeg"),
    ("jpeg", "image/jpeg"),
    ("gif", "image/gif"),
    ("webp", "image/webp"),
];

/// The media type of an image file, by its extension; None for anything else.
pub fn media_type(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    KINDS.iter().find(|k| k.0 == ext).map(|k| k.1)
}

fn extension(media_type: &str) -> Option<&'static str> {
    KINDS.iter().find(|k| k.1 == media_type).map(|k| k.0)
}

pub fn dir() -> PathBuf {
    super::session::chats_dir().join("images")
}

/// Keeps an image's bytes (once per content) and gives the file's path.
pub fn store(bytes: &[u8], media_type: &str) -> Option<PathBuf> {
    let ext = extension(media_type)?;
    let name = format!("{}.{ext}", sha1_smol::Sha1::from(bytes).digest());
    let dir = dir();
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(name);
    if !path.exists() {
        std::fs::write(&path, bytes).ok()?;
    }
    Some(path)
}

/// Keeps a file the user picked or dropped, when it is an image.
pub fn store_file(path: &Path) -> Option<PathBuf> {
    let media = media_type(path)?;
    store(&std::fs::read(path).ok()?, media)
}

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

pub fn encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

pub fn decode(text: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut acc = 0u32;
    let mut bits = 0;
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' => break,
            b'\r' | b'\n' | b' ' => continue,
            _ => return None,
        } as u32;
        acc = acc << 6 | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Some(out)
}

/// An image block of a tool result or message (`{"type":"image","source":{"type":"base64",…}}`), kept as a file.
pub fn store_block(block: &serde_json::Value) -> Option<PathBuf> {
    let source = block.get("source")?;
    let media = source.get("media_type")?.as_str()?;
    let bytes = decode(source.get("data")?.as_str()?)?;
    store(&bytes, media)
}

/// The image block Claude reads for a file.
pub fn block(path: &Path) -> Option<serde_json::Value> {
    let media = media_type(path)?;
    let bytes = std::fs::read(path).ok()?;
    Some(serde_json::json!({
        "type": "image",
        "source": { "type": "base64", "media_type": media, "data": encode(&bytes) },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64_round_trips() {
        for text in ["", "f", "fo", "foo", "foob", "fooba", "foobar"] {
            let e = encode(text.as_bytes());
            assert_eq!(decode(&e).unwrap(), text.as_bytes(), "{e}");
        }
        assert_eq!(encode(b"foobar"), "Zm9vYmFy");
        assert_eq!(encode(b"fo"), "Zm8=");
        assert_eq!(decode("Zm9v\nYg==").unwrap(), b"foob");
        assert!(decode("Zm9v!").is_none());
    }

    #[test]
    fn knows_image_files() {
        assert_eq!(media_type(Path::new("a/shot.PNG")), Some("image/png"));
        assert_eq!(media_type(Path::new("cover.jpeg")), Some("image/jpeg"));
        assert_eq!(media_type(Path::new("notes.txt")), None);
    }
}
