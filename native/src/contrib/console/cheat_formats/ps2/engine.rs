//! Converting PS2 code lists between devices and encryptions, as omniconvert does (`packs/ps2/src/cheats/omni/
//! engine.ts`): every cheat (a description and its codes) is decrypted from the input format (state such as the
//! Action Replay seed or CodeBreaker's key carries on to the next cheat), translated from the input device's code
//! types to the output device's, then encrypted. Titles in quotes ("Game") start a new game: CodeBreaker's key
//! starts afresh there, as in cb2util.

use super::ar2::{
    AR1_SEED, Ar2Seed, ar1_batch_decrypt, ar1_batch_encrypt, ar2_add_key_code, ar2_batch_decrypt,
    ar2_batch_encrypt,
};
use super::armax;
use super::codebreaker::{CodeBreaker, is_beefcode};
use super::gs3::{self, Gs3};
use super::translate::{Device, translate, translate_error};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Crypt {
    Ar1,
    Ar2,
    Armax,
    Cb,
    Cb7Common,
    Gs3,
    Gs5,
    MaxRaw,
    Raw,
    Cb7Keyed,
}

pub struct Ps2Format {
    pub id: &'static str,
    pub name: &'static str,
    pub device: Device,
    pub crypt: Crypt,
    pub description: &'static str,
}

const fn f(
    id: &'static str,
    name: &'static str,
    device: Device,
    crypt: Crypt,
    description: &'static str,
) -> Ps2Format {
    Ps2Format {
        id,
        name,
        device,
        crypt,
        description,
    }
}

/// The formats, as omniconvert lists them (with cb2util's keyed CodeBreaker v7 added).
pub const PS2_FORMATS: [Ps2Format; 13] = [
    f(
        "ps2.raw",
        "Raw (unencrypted)",
        Device::Std,
        Crypt::Raw,
        "Address and value as the game sees them: 2096F5B8 000000BE.",
    ),
    f(
        "ps2.ar-raw",
        "Raw for Action Replay / GameShark v1-v2",
        Device::Ar2,
        Crypt::Raw,
        "Unencrypted, with Action Replay's code types.",
    ),
    f(
        "ps2.cb-raw",
        "Raw for CodeBreaker / Xploder v1-v3",
        Device::Cb,
        Crypt::Raw,
        "Unencrypted, with CodeBreaker's code types.",
    ),
    f(
        "ps2.gs3-raw",
        "Raw for GameShark v3+ / Xploder v4+",
        Device::Gs3,
        Crypt::Raw,
        "Unencrypted, with GameShark 3's code types.",
    ),
    f(
        "ps2.maxraw",
        "Raw for Action Replay MAX",
        Device::Armax,
        Crypt::MaxRaw,
        "Unencrypted AR MAX code types, as hex.",
    ),
    f(
        "ps2.ar1",
        "Action Replay v1 / Interact GameShark v1 / Swap Magic Coder",
        Device::Ar1,
        Crypt::Ar1,
        "Encrypted with the fixed v1 seed.",
    ),
    f(
        "ps2.ar2",
        "Action Replay v2 / Interact GameShark v2",
        Device::Ar2,
        Crypt::Ar2,
        "Keyed by a DEADFACE code; enable codes get one first.",
    ),
    f(
        "ps2.armax",
        "Action Replay MAX",
        Device::Armax,
        Crypt::Armax,
        "XXXX-XXXX-XXXXX codes; each cheat starts with a verifier line (game id, region).",
    ),
    f(
        "ps2.cb",
        "CodeBreaker v1+ / Xploder v1-v3",
        Device::Cb,
        Crypt::Cb,
        "v1 encryption, and v7 after a BEEFC0DE code. Reads raw, v1 and v7 codes.",
    ),
    f(
        "ps2.cb7",
        "CodeBreaker v7+ (with key line)",
        Device::Cb,
        Crypt::Cb7Keyed,
        "Each game starts with the common key B4336FA9 4DFEFB79 (BEEFC0DE 00000000).",
    ),
    f(
        "ps2.cb7-common",
        "CodeBreaker v7 Common (no key line)",
        Device::Cb,
        Crypt::Cb7Common,
        "v7 with the common key assumed, as CMGSCCC.com lists codes.",
    ),
    f(
        "ps2.gs3",
        "GameShark v3-v4 / Xploder v4",
        Device::Gs3,
        Crypt::Gs3,
        "Each code carries its key (1-4).",
    ),
    f(
        "ps2.gs5",
        "GameShark v5+ / Xploder v5 (with verifier)",
        Device::Gs3,
        Crypt::Gs5,
        "As v3, with a 76 verifier line holding the codes' CRC.",
    ),
];

pub struct ConvertOptions<'a> {
    /// AR MAX output: the game id (13 bits) and region (0 USA, 1 PAL, 2 Japan) for new verifiers.
    pub armax_game_id: u32,
    pub armax_region: u32,
    /// "Raw for Action Replay MAX" input: whether each cheat starts with its verifier (omniconvert's manual mode).
    pub max_raw_has_verifier: bool,
    /// GameShark output key, 1-4.
    pub gs3_key: u32,
    /// Action Replay v2 output seed, for the DEADFACE code.
    pub ar2_seed: u32,
    /// Random numbers 0-32767, for AR MAX code ids.
    pub random: &'a mut dyn FnMut() -> u32,
}

impl<'a> ConvertOptions<'a> {
    pub fn new(random: &'a mut dyn FnMut() -> u32) -> Self {
        Self {
            armax_game_id: 0x1b00,
            armax_region: 0,
            max_raw_has_verifier: false,
            gs3_key: 4,
            ar2_seed: AR1_SEED,
            random,
        }
    }
}

struct Cheat {
    text: Vec<String>,
    code: Vec<u32>,
    error: u32,
    title: bool,
}

impl Cheat {
    fn new() -> Self {
        Self {
            text: Vec::new(),
            code: Vec::new(),
            error: 0,
            title: false,
        }
    }
}

/// `AAAAAAAA VVVVVVVV` (the space optional), the two words.
pub fn hex_pair(line: &str) -> Option<(u32, u32)> {
    let compact: String = line.split_whitespace().collect();
    let words = line.split_whitespace().count();
    if compact.len() != 16 || words > 2 || !compact.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    if words == 2 && line.split_whitespace().next()?.len() != 8 {
        return None;
    }
    Some((
        u32::from_str_radix(&compact[..8], 16).ok()?,
        u32::from_str_radix(&compact[8..], 16).ok()?,
    ))
}

/// A `"Game"` title line.
fn is_title(line: &str) -> bool {
    let t = line.trim();
    t.len() >= 2 && t.starts_with('"') && t.ends_with('"')
}

/// Splits a list into cheats: description lines, then code lines. Blank lines and titles are kept as text.
fn parse(text: &str) -> Vec<Cheat> {
    let mut cheats: Vec<Cheat> = Vec::new();
    // Whether the last cheat is the one code lines go to.
    let mut current = false;
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let hex = hex_pair(line);
        let max = armax::is_code(line.trim()).then(|| armax::from_text(line.trim()));
        if hex.is_some() || max.is_some() {
            if !current {
                cheats.push(Cheat::new());
                current = true;
            }
            let words = hex.map(|(a, v)| [a, v]).or(max).unwrap_or_default();
            cheats.last_mut().unwrap().code.extend(words);
            continue;
        }
        let title = is_title(line);
        let has_code = current && !cheats.last().unwrap().code.is_empty();
        if line.trim().is_empty() || title || has_code {
            if line.trim().is_empty() || title {
                cheats.push(Cheat {
                    text: vec![line.to_owned()],
                    title,
                    ..Cheat::new()
                });
                current = false;
                continue;
            }
            current = false;
        }
        if !current {
            cheats.push(Cheat::new());
            current = true;
        }
        cheats.last_mut().unwrap().text.push(line.to_owned());
    }
    cheats
}

fn format(id: &str) -> Option<&'static Ps2Format> {
    PS2_FORMATS.iter().find(|f| f.id == id)
}

fn fresh_cb(crypt: Crypt) -> CodeBreaker {
    let mut cb = CodeBreaker::default();
    if crypt == Crypt::Cb7Common {
        cb.set_common_v7();
    }
    cb
}

/// Converts a code list from one format to another; descriptions, titles and blank lines are kept.
pub fn convert(
    text: &str,
    from_id: &str,
    to_id: &str,
    options: &mut ConvertOptions,
) -> Result<String, String> {
    let (Some(from), Some(to)) = (format(from_id), format(to_id)) else {
        return Err(format!(
            "Unknown format {}.",
            if format(from_id).is_some() {
                to_id
            } else {
                from_id
            }
        ));
    };
    let mut cheats = parse(text);
    let mut ar2 = Ar2Seed::new(options.ar2_seed);
    let mut game_id = options.armax_game_id;
    let mut region = options.armax_region;

    // Decrypt and translate every cheat. (GameShark's seed tables and line state carry over, as in omniconvert.)
    let mut gs3 = Gs3::new();
    let mut cb = fresh_cb(from.crypt);
    let mut beefcodf = false;
    let mut fix_beef = 0;
    for cheat in &mut cheats {
        if cheat.title {
            cb = fresh_cb(from.crypt);
            beefcodf = false;
            fix_beef = 0;
        }
        if cheat.code.is_empty() {
            continue;
        }
        let code = &mut cheat.code;
        match from.crypt {
            Crypt::Ar1 => ar1_batch_decrypt(code),
            Crypt::Ar2 => ar2_batch_decrypt(code, &mut ar2),
            Crypt::Armax => match armax::decrypt_full(code, &mut ar2) {
                Some(ids) => {
                    game_id = ids.game_id;
                    region = ids.region;
                }
                None => cheat.error = 0xff,
            },
            Crypt::Cb | Crypt::Cb7Common | Crypt::Cb7Keyed => {
                let mut out = Vec::new();
                for pair in code.as_chunks::<2>().0 {
                    let (a, v) = cb.decrypt(pair[0], pair[1]);
                    // Beefcodes, and the lines that only key the cipher, are left out (as cb2util and omniconvert do).
                    if beefcodf {
                        beefcodf = false;
                        continue;
                    }
                    if fix_beef > 0 {
                        if a == 0x000f_fffe || a == 0x000f_ffff {
                            fix_beef -= 1;
                            continue;
                        }
                        fix_beef = 0;
                    }
                    if is_beefcode(a) {
                        beefcodf = a & 1 == 1;
                        fix_beef = 2;
                        continue;
                    }
                    out.extend([a, v]);
                }
                *code = out;
            }
            Crypt::Gs3 | Crypt::Gs5 => gs3.batch_decrypt(code),
            Crypt::MaxRaw | Crypt::Raw => {}
        }
        if code.is_empty() {
            continue;
        }
        if from.device == Device::Armax
            && to.device != Device::Armax
            && (from.crypt == Crypt::Armax || options.max_raw_has_verifier)
        {
            let lines = armax::verifier_lines(code).unwrap_or(0);
            code.drain(..(lines * 2).min(code.len()));
        }
        let mut error = 0;
        if code.len() > 1 {
            let (translated, e) = translate(code, from.device, to.device);
            *code = translated;
            error = e;
        }
        // AR MAX output needs a verifier: new for other devices' codes, and for AR MAX raw input that has none.
        if error == 0 && to.device == Device::Armax {
            let from_other = from.device != Device::Armax && code.len() > 1;
            let raw_without = from.device == Device::Armax
                && from.crypt != Crypt::Armax
                && !options.max_raw_has_verifier;
            if from_other || raw_without {
                let verifier = armax::make_verifier(code, game_id, region, &mut *options.random);
                code.splice(0..0, verifier);
            }
        }
        if cheat.error == 0 {
            cheat.error = error;
        }
    }

    // Encrypt them.
    let mut cb_out = fresh_cb(to.crypt);
    let mut game_started = false;
    let mut out: Vec<String> = Vec::new();
    for cheat in &mut cheats {
        if cheat.title {
            cb_out = fresh_cb(to.crypt);
            game_started = false;
        }
        let code = &mut cheat.code;
        // Failed cheats are encrypted too (their codes so far), as omniconvert does.
        if !code.is_empty() {
            match to.crypt {
                Crypt::Ar1 => ar1_batch_encrypt(code),
                Crypt::Ar2 => {
                    ar2_add_key_code(code, &mut ar2);
                    ar2_batch_encrypt(code, &mut ar2);
                }
                Crypt::Armax => {
                    if !armax::encrypt_full(code, &mut ar2) && cheat.error == 0 {
                        cheat.error = 0xff;
                    }
                }
                Crypt::Cb | Crypt::Cb7Common | Crypt::Cb7Keyed => {
                    let mut enc = Vec::new();
                    if to.crypt == Crypt::Cb7Keyed && !game_started && !is_beefcode(code[0]) {
                        let (a, v) = cb_out.encrypt(0xbeef_c0de, 0);
                        enc.extend([a, v]);
                    }
                    for pair in code.as_chunks::<2>().0 {
                        let (a, v) = cb_out.encrypt(pair[0], pair[1]);
                        enc.extend([a, v]);
                    }
                    *code = enc;
                }
                Crypt::Gs3 => gs3.batch_encrypt(code, options.gs3_key),
                Crypt::Gs5 => {
                    gs3.batch_encrypt(code, options.gs3_key);
                    gs3::add_verifier(code);
                }
                Crypt::MaxRaw | Crypt::Raw => {}
            }
            game_started = true;
        }
        out.append(&mut cheat.text);
        for pair in cheat.code.as_chunks::<2>().0 {
            out.push(if to.crypt == Crypt::Armax {
                armax::to_text(pair[0], pair[1])
            } else {
                format!("{:08X} {:08X}", pair[0], pair[1])
            });
        }
        if cheat.error != 0 {
            out.push(format!("// {}", translate_error(cheat.error)));
        }
    }
    Ok(out.join("\n"))
}

/// The hex pairs of a list.
fn hex_pairs(text: &str) -> Vec<(u32, u32)> {
    text.lines().filter_map(hex_pair).collect()
}

/// How much a list looks like plain codes: the share of lines whose address word leaves bits 25-27 clear (PS2
/// addresses fit in 25 bits). Second lines of long codes count against it a little; encrypted words pass 1 in 8.
fn plainness(text: &str) -> f64 {
    let codes = hex_pairs(text);
    if codes.is_empty() {
        return 0.;
    }
    codes.iter().filter(|(a, _)| (a >> 25) & 7 == 0).count() as f64 / codes.len() as f64
}

/// The format a list is most likely in: by its markers, else by which decryption gives the plainest codes.
pub fn detect(text: &str) -> Option<&'static str> {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !is_title(l))
        .collect();
    let max = lines.iter().filter(|l| armax::is_code(l)).count();
    let hex = hex_pairs(text);
    if max > 0 && hex.is_empty() {
        return Some("ps2.armax");
    }
    if hex.is_empty() {
        return None;
    }
    if hex
        .iter()
        .any(|&(a, v)| is_beefcode(a) || is_beefcode(CodeBreaker::default().decrypt(a, v).0))
    {
        return Some("ps2.cb");
    }
    if hex
        .iter()
        .any(|&(a, v)| a == 0xdead_face || Ar2Seed::new(AR1_SEED).decrypt(a, v).0 == 0xdead_face)
    {
        return Some("ps2.ar2");
    }
    if hex.iter().any(|(a, _)| a >> 24 == 0x76 || a >> 24 == 0x77) {
        return Some("ps2.gs5");
    }
    let raw = plainness(text);
    if raw >= 0.75 {
        return Some("ps2.raw");
    }
    let mut best = ("ps2.raw", raw);
    for (id, device) in [
        ("ps2.cb", "ps2.cb-raw"),
        ("ps2.cb7-common", "ps2.cb-raw"),
        ("ps2.ar1", "ps2.ar-raw"),
        ("ps2.gs3", "ps2.gs3-raw"),
    ] {
        let mut random = || 0;
        let score = convert(text, id, device, &mut ConvertOptions::new(&mut random))
            .map(|t| plainness(&t))
            .unwrap_or(0.);
        if score > best.1 {
            best = (id, score);
        }
    }
    Some(best.0)
}
